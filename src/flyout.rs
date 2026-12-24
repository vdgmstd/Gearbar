//! Tray/taskbar flyout (left or right click): mockup chrome, device rows, Settings cascade.
use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWM_WINDOW_CORNER_PREFERENCE, DWMNCRENDERINGPOLICY, DWMNCRP_ENABLED, DWMWA_NCRENDERING_POLICY, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_ROUND, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, GetAsyncKeyState, GetCapture, ReleaseCapture, SetCapture, SetFocus, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
    VK_ESCAPE, VK_LBUTTON, VK_RBUTTON, VK_RETURN,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

use gearbar::audio_endpoints::{self as audio, DeviceAudio, Flow};
use gearbar::device::DeviceStatus;
use gearbar::i18n::{tr, trf};
use gearbar::icons::{self, Icon};
use gearbar::lighting::{self, Edit, Effect, Kind, Light, Looks, Note};
use gearbar::ui_fonts;
use gearbar::util::wide;

use crate::{chart, dpi, estimate, history, preferences::DisplayPlacement, setup, soft_shadow, strip};

const CLASS: PCWSTR = w!("GearBarFlyout");
const SETTINGS_CLASS: PCWSTR = w!("GearBarFlyoutSettings");
const MONITORS_CLASS: PCWSTR = w!("GearBarFlyoutMonitors");
const LANGUAGES_CLASS: PCWSTR = w!("GearBarFlyoutLanguages");
const SETUP_DIALOG_CLASS: PCWSTR = w!("GearBarSetupDialog");
const SETUP_PROGRESS_CLASS: PCWSTR = w!("GearBarSetupProgress");
const SETUP_PERCENT_CLASS: PCWSTR = w!("GearBarSetupPercent");
const WM_SETUP_PROGRESS: u32 = WM_APP + 50;
const WM_SETUP_DONE: u32 = WM_APP + 51;
const SETUP_EDIT_ID: isize = 2001;
const DIALOG_BTN_H: i32 = 32;
const DIALOG_BTN_W: i32 = 88;
const ROW: i32 = 62;
const ACTION: i32 = 42;
const HEADER: i32 = 46;
const FOOTER: i32 = 46;
const PAD: i32 = 12;
const MIN_WIDTH: i32 = 320;
/// Gap between a 16 px list icon and its text: the flyout's one text column (header, rows).
const LIST_TEXT_GAP: i32 = 12;
/// Drawn battery glyph (right-aligned action cluster).
const EYE_SIZE: i32 = 16;
/// Device icon in the rows (Windows 11 list items with two lines of text use 24 px).
const DEVICE_ICON: i32 = 24;
/// Baseline to baseline between a row's name and its status line.
const ROW_PITCH: i32 = 20;
/// Gap between pencil · eye · battery: the margin and the icon-to-text gap, so the row reads evenly.
const EYE_GAP: i32 = 12;
/// Command bar buttons: the same space before the icon, between icon and label, and after the
/// label, so the button padding equals the icon-to-text gap.
const ICON_TEXT_GAP: i32 = 8;
/// Headphones / microphone buttons under an audio device's name: their row, the button height (the
/// header's pin / close buttons are this square too), the space between a mute button and its
/// "Don't allow" button, and between the headphones and the microphone.
const AUDIO_ROW: i32 = 36;
/// Section header above each group of devices (Audio, Mice and keyboards, ...).
const GROUP_H: i32 = 32;
const PILL_H: i32 = 28;
/// A ready colour of the lights.
const SWATCH: i32 = 18;
/// The lights' effect buttons: from line to line, side by side, the "Scenes" heading, and the room
/// under them.
const EFFECT_LINE: i32 = 34;
const EFFECT_GAP: i32 = 6;
const SCENES_H: i32 = 26;
const EFFECTS_END: i32 = 8;
const PAIR_GAP: i32 = 4;
const PILL_GAP: i32 = 12;
const SETTINGS_WIDTH: i32 = 280;
/// Minimum equal width for each Left / Right / Off place cell (logical px).
const PLACE_CELL_W: i32 = 56;
/// Reserved width for the "Display N" label column (before the three place cells).
const PLACE_LABEL_MIN: i32 = 88;
/// Trailing inset after the Off column: the row highlight inset, so the cells line up with it.
const PLACE_RIGHT_PAD: i32 = 2;
/// Gap between place label and its check icon inside a cell.
const PLACE_CHECK_GAP: i32 = 4;
/// Gap between flyout ↔ settings ↔ monitors so each window's drop shadow can show.
const CASCADE_GAP: i32 = 4;
const OUTSIDE_TIMER: usize = 1;
const SETTINGS_HOVER_TIMER: usize = 2;
const SETTINGS_CLOSE_TIMER: usize = 3;
const MONITORS_HOVER_TIMER: usize = 4;
const LANGUAGES_HOVER_TIMER: usize = 5;
const SETTINGS_HOVER_MS: u32 = 160;
const SETTINGS_CLOSE_MS: u32 = 220;
/// Soft feather radius (logical px) for elevated cards.
const SHADOW_FEATHER: i32 = soft_shadow::FEATHER_LOGICAL;
const MINT: [u8; 3] = [0x77, 0xDD, 0xAA];
const CORAL: [u8; 3] = [0xFF, 0x6B, 0x6B];
const EDIT_ID: isize = 1001;
const WM_EDIT_SAVE: u32 = WM_APP + 40;
const WM_EDIT_CANCEL: u32 = WM_APP + 41;
const DRAG_THRESHOLD: i32 = 6;

#[derive(Clone, PartialEq, Eq)]
pub enum Action {
    Refresh,
    SetupDevice,
    CycleLowBattery,
    ToggleStartup,
    ToggleLight,
    /// Settings → show asleep / disconnected devices on the taskbar strip.
    ToggleOffline,
    ToggleWidget,
    /// Per-monitor strip placement (Left / Right / Off).
    SetMonitorPlacement {
        index: u16,
        place: DisplayPlacement,
    },
    /// Settings → Language side list (index into [`gearbar::i18n::language_menu_choices`]).
    SetLanguage {
        index: u16,
    },
    /// Toggle taskbar-strip visibility for this device key (persisted in preferences.hidden).
    ToggleVisibility(String),
    /// Persist a custom display name (empty string clears the override).
    RenameDevice {
        key: String,
        name: String,
    },
    /// The icon the user picked for a device (a `device_icons` id; it also sets the device's
    /// section); `None` goes back to the detected one.
    SetDeviceIcon {
        key: String,
        icon: Option<String>,
    },
    /// Replace preferences.order after a flyout drag-reorder (top = leftmost strip).
    Reorder(Vec<String>),
    /// Copy the diagnostic device report to the clipboard.
    CopyDeviceReport,
    /// Settings window → taskbar widget look (strip::STYLE_*).
    SetStripStyle(u8),
    /// Settings window → low-battery warning level (one of LOW_BATTERY_CHOICES).
    SetLowBattery(i32),
    /// Settings window → devices kept on the taskbar while none is online (KEEP_LAST_CHOICES).
    SetKeepLast(u8),
    /// Flyout → the "Disconnected devices" section folded (false) or unfolded (true).
    SetOfflineOpen(bool),
    /// Flyout → the "Lighting" section folded (false) or unfolded (true).
    SetLightsOpen(bool),
    /// Flyout → a device's options folded (false) or unfolded (true).
    SetExpanded {
        key: String,
        open: bool,
    },
    /// Flyout footer → open the settings window.
    OpenSettings,
    /// Settings window → "Fix Bluetooth sound quality" on / off.
    ToggleBluetoothSoundFix,
    /// Flyout → the user allowed (true) or did not allow (false) a Bluetooth device's microphone:
    /// remembered, so the sound fix leaves an allowed one be.
    SetMicAllowed {
        key: String,
        allowed: bool,
    },
    /// Flyout → looks chosen for lights; `settled` is false while a slider is still dragged.
    SetLights {
        looks: Looks,
        settled: bool,
    },
    /// Settings window → look for updates by itself on / off.
    ToggleUpdateCheck,
    /// Settings window → install updates by itself on / off.
    ToggleUpdateInstall,
    /// Settings window → save a backup to a file / restore one / show the automatic ones.
    SaveBackup,
    RestoreBackup,
    OpenBackups,
    /// Manual update check, or install when a release is already queued.
    CheckUpdates,
    Exit,
}

#[derive(Clone)]
pub struct MonitorChoice {
    pub id: String,
    pub label: String,
    pub placement: DisplayPlacement,
    pub connected: bool,
}

#[derive(Clone)]
pub struct SettingsState {
    pub widget: bool,
    pub startup: bool,
    pub light: bool,
    pub show_offline: bool,
    /// Taskbar widget look (strip::STYLE_*).
    pub strip_style: u8,
    /// Low-battery warning level in percent.
    pub low_battery: i32,
    /// Devices kept on the taskbar while none is online.
    pub keep_last: u8,
    /// Saved language choice: `"auto"` or a language code.
    pub language: String,
    pub monitors: Vec<MonitorChoice>,
    /// Open cascades to the right of the parent (strip is on the left of its monitor).
    pub cascade_open_right: bool,
    /// True when an update is ready to install (label → "Install update").
    pub update_ready: bool,
    /// Background job running — grays Copy / Check updates.
    pub busy: bool,
    /// Devices whose icon the user picked (the icon picker marks theirs, the others "Automatic").
    pub custom_icons: BTreeSet<String>,
    /// The flyout's "Disconnected devices" section is unfolded.
    pub offline_open: bool,
    /// The "Lighting" section is unfolded.
    pub lights_open: bool,
    /// Devices whose options are unfolded.
    pub expanded: BTreeSet<String>,
    /// "Fix Bluetooth sound quality" is on.
    pub bt_sound_fix: bool,
    pub update_check: bool,
    pub update_install: bool,
    /// The backup buttons work: not with `--demo`, which leaves everything as it is.
    pub backup: bool,
}

#[derive(Clone, Default)]
struct RowHit {
    top: i32,
    bottom: i32,
    /// Horizontal bounds (footer segments / header buttons). Full width when right <= 0.
    left: i32,
    right: i32,
    action: Option<Action>,
    device_key: Option<String>,
    /// Hit target for the strip-visibility eye (or ✗ cancel while renaming).
    eye: Option<RECT>,
    /// Hit target for pencil / ✓ save while renaming.
    pencil: Option<RECT>,
    /// Header close / pin (handled without Action enum).
    chrome: Option<ChromeHit>,
    hoverable: bool,
    /// Headphones / microphone buttons of an audio device.
    audio: Vec<AudioHit>,
    /// The device icon: opens the icon picker.
    kind_icon: Option<RECT>,
    /// The chevron that folds and unfolds the device's options.
    fold: Option<RECT>,
    /// The mouse settings among the options.
    options: Vec<OptionHit>,
    /// A row of the "Lighting" section: its light's key (`device_key` is None then).
    light: Option<String>,
}

/// A mouse setting under a mouse's row (Windows' own, for every mouse).
#[derive(Clone, Copy, PartialEq)]
enum OptionHit {
    /// The pointer-speed slider: its hit area and its track's ends.
    Speed { rect: RECT, left: i32, right: i32 },
    /// "Enhance pointer precision": the check box with its label.
    Precision(RECT),
    /// "Turn off" / "Disconnect": ends the device's Bluetooth link.
    Disconnect(RECT),
    /// "Remove": unpairs the device from Windows (after asking).
    Remove(RECT),
    /// A light's switch.
    LightPower(RECT),
    /// A light's brightness slider: its hit area and its track's ends.
    Brightness { rect: RECT, left: i32, right: i32 },
    /// A colour of the row of swatches (0x00BBGGRR).
    Swatch { rect: RECT, color: u32 },
    /// The hue slider under the swatches.
    Hue { rect: RECT, left: i32, right: i32 },
    /// An effect button.
    Effect { rect: RECT, effect: Effect },
}

/// What a slider drag moves, with its track's ends.
#[derive(Clone, PartialEq)]
enum SliderDrag {
    Speed(i32, i32),
    /// A light's brightness.
    Brightness(String, i32, i32),
    /// A light's colour.
    Hue(String, i32, i32),
}

/// The ready colours: white, then around the wheel.
const SWATCHES: [u32; 9] =
    [0x00FF_FFFF, 0x0000_00FF, 0x0000_80FF, 0x0000_FFFF, 0x0000_FF00, 0x00FF_FF00, 0x00FF_0000, 0x00FF_0080, 0x00FF_00FF];

impl OptionHit {
    fn rect(&self) -> RECT {
        match *self {
            OptionHit::Speed { rect, .. } | OptionHit::Precision(rect) | OptionHit::Disconnect(rect) | OptionHit::Remove(rect) => rect,
            OptionHit::LightPower(rect)
            | OptionHit::Brightness { rect, .. }
            | OptionHit::Swatch { rect, .. }
            | OptionHit::Hue { rect, .. }
            | OptionHit::Effect { rect, .. } => rect,
        }
    }
}

/// One button of the icon picker: an icon (`device_icons` id), or `None` for "detect automatically".
#[derive(Clone, Copy, PartialEq)]
struct PickHit {
    rect: RECT,
    id: Option<&'static str>,
}

/// The icon picker: a dropdown under a device's icon with a search box and every icon.
struct IconPicker {
    key: String,
    query: String,
    edit: HWND,
    font: HFONT,
}

/// Where the icon picker's parts sit in the flyout.
struct PickerLayout {
    card: RECT,
    search: RECT,
    cells: Vec<RECT>,
    auto: RECT,
}

/// One part of a headphones / microphone pill: the mute toggle, or its "Allow / Don't allow" end.
#[derive(Clone, Copy, PartialEq)]
struct AudioHit {
    rect: RECT,
    flow: Flow,
    allow: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ChromeHit {
    Close,
    Pin,
    /// The "Disconnected devices" header.
    FoldOffline,
    /// The "Lighting" header.
    FoldLights,
}

struct EditState {
    key: String,
    hwnd: HWND,
    font: HFONT,
}

struct RowDrag {
    key: String,
    origin: POINT,
    cursor: POINT,
    started: Instant,
    /// None until movement threshold — then live reorder is active.
    active: bool,
    /// Cursor Y − row top at press; keeps the grab point under the pointer while floating.
    grab_offset_y: i32,
}

/// Hover tip for a flyout hit rect (eye, pencil, ✓/✗, chrome).
#[derive(Clone)]
struct TipHit {
    rect: RECT,
    tip: String,
}

#[derive(Clone)]
struct View {
    readings: Vec<DeviceStatus>,
    /// Preference `hidden` set (plus PC-battery opt-in key) — drives open/closed eye.
    hidden: BTreeSet<String>,
    low_battery: i32,
    settings: SettingsState,
    /// Headphones / microphone state of the devices that have audio endpoints, read from Windows.
    audio: HashMap<String, DeviceAudio>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SettingsItem {
    ShowWidgetOn,
    ToggleWidget,
    ToggleStartup,
    ToggleLight,
    ToggleOffline,
    ShowLanguage,
    CycleLowBattery,
    CopyDeviceReport,
    CheckUpdates,
    /// Quit the process (tray icon + strips).
    Exit,
    /// Grid cell: monitor row × Left / Right / Off.
    MonitorPlace {
        index: u16,
        place: DisplayPlacement,
    },
    /// Side list: Automatic / language name.
    LanguagePick {
        index: u16,
    },
}

#[derive(Clone)]
struct SettingsHit {
    top: i32,
    bottom: i32,
    /// Horizontal bounds for grid cells; full width when right <= 0.
    left: i32,
    right: i32,
    item: SettingsItem,
}

thread_local! {
    static WINDOW: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
    static SETTINGS_HWND: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
    static MONITORS_HWND: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
    static LANGUAGES_HWND: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
    static DPI: Cell<i32> = const { Cell::new(96) };
    static HITS: Cell<Vec<RowHit>> = const { Cell::new(Vec::new()) };
    static SETTINGS_HITS: Cell<Vec<SettingsHit>> = const { Cell::new(Vec::new()) };
    static MONITOR_HITS: Cell<Vec<SettingsHit>> = const { Cell::new(Vec::new()) };
    static LANGUAGE_HITS: Cell<Vec<SettingsHit>> = const { Cell::new(Vec::new()) };
    static ACTION_TX: Cell<Option<mpsc::Sender<Action>>> = const { Cell::new(None) };
    static VIEW: RefCell<Option<View>> = const { RefCell::new(None) };
    /// The flyout that is fading out after `close`, with what it showed (it may still repaint).
    static CLOSING: RefCell<Option<(HWND, View)>> = const { RefCell::new(None) };
    /// The offset the open flyout rose from (towards its taskbar); closing sinks back that way.
    static RISE: Cell<i32> = const { Cell::new(0) };
    /// The flyout's tooltip targets, as last painted.
    static TIP_HITS: RefCell<Vec<TipHit>> = const { RefCell::new(Vec::new()) };
    static HOVER: Cell<usize> = const { Cell::new(usize::MAX) };
    /// The button under the pointer (headphones / microphone, the icon picker's).
    static BUTTON_HOVER: Cell<Option<RECT>> = const { Cell::new(None) };
    static SETTINGS_HOVER: Cell<usize> = const { Cell::new(usize::MAX) };
    static MONITOR_HOVER: Cell<usize> = const { Cell::new(usize::MAX) };
    static LANGUAGE_HOVER: Cell<usize> = const { Cell::new(usize::MAX) };
    static SETTINGS_ARMED: Cell<bool> = const { Cell::new(false) };
    static SETTINGS_ROW_TOP: Cell<i32> = const { Cell::new(0) };
    static LANGUAGE_ROW_TOP: Cell<i32> = const { Cell::new(0) };
    static SETTINGS_EXPANDED: Cell<bool> = const { Cell::new(false) };
    static EDIT: RefCell<Option<EditState>> = const { RefCell::new(None) };
    static EDIT_PREV: Cell<isize> = const { Cell::new(0) };
    static EDIT_BRUSH: Cell<HBRUSH> = const { Cell::new(HBRUSH(std::ptr::null_mut())) };
    static ROW_DRAG: RefCell<Option<RowDrag>> = const { RefCell::new(None) };
    static INSERT_Y: Cell<i32> = const { Cell::new(-1) };
    static PINNED: Cell<bool> = const { Cell::new(false) };
    /// The "Disconnected devices" section is unfolded (saved in preferences; folded by default).
    static OFFLINE_OPEN: Cell<bool> = const { Cell::new(false) };
    /// Devices whose options are unfolded (saved in preferences; folded by default).
    static EXPANDED: RefCell<BTreeSet<String>> = const { RefCell::new(BTreeSet::new()) };
    /// Windows' pointer speed and precision, read when the flyout opens or refreshes.
    static POINTER: Cell<gearbar::pointer::PointerState> = Cell::new(gearbar::pointer::PointerState::default());
    /// A device's options folding or unfolding: its key, how much of them shows (0-1) and
    /// whether they are opening.
    static FOLD_ANIM: RefCell<Option<(String, f32, bool)>> = const { RefCell::new(None) };
    /// The icon picker unfolding or folding: how much of its card shows (0-1), and whether it is
    /// opening.
    static PICKER_ANIM: Cell<Option<(f32, bool)>> = const { Cell::new(None) };
    /// The "Disconnected devices" section folding or unfolding: how much of it shows (0-1).
    static OFFLINE_ANIM: Cell<Option<f32>> = const { Cell::new(None) };
    /// The same for the "Lighting" section.
    static LIGHTS_OPEN: Cell<bool> = const { Cell::new(true) };
    static LIGHTS_ANIM: Cell<Option<f32>> = const { Cell::new(None) };
    /// How far the device list is scrolled when it does not fit the screen (the header and the
    /// command bar stay put).
    static LIST_SCROLL: Cell<i32> = const { Cell::new(0) };
    /// The pointer-speed slider's track (left, right) while its thumb is being dragged.
    static SLIDER_DRAG: RefCell<Option<SliderDrag>> = const { RefCell::new(None) };
    /// The lights of the "Lighting" section (`set_lights`).
    static LIGHTS: RefCell<Vec<Light>> = const { RefCell::new(Vec::new()) };
    /// The open icon picker, its buttons and card (for hit tests) and its search box's place.
    static PICKER: RefCell<Option<IconPicker>> = const { RefCell::new(None) };
    static PICKER_HITS: Cell<Vec<PickHit>> = const { Cell::new(Vec::new()) };
    static PICKER_CARD: Cell<Option<RECT>> = const { Cell::new(None) };
    static PICKER_SEARCH: Cell<Option<RECT>> = const { Cell::new(None) };
}

fn s(v: i32) -> i32 {
    strip::scaled(v, DPI.get())
}

/// Where text starts in the header and the device rows: left margin, device icon, gap.
/// Where the device's name starts: after its icon's box, the room a wide icon may take past the
/// box (it grows to both sides, see `icons::draw_device`) and the usual gap.
fn text_column() -> i32 {
    s(PAD) + s(DEVICE_ICON) + s(DEVICE_ICON) / 8 + s(LIST_TEXT_GAP)
}

pub fn is_open() -> bool {
    let hwnd = WINDOW.get();
    !hwnd.is_invalid() && unsafe { IsWindow(Some(hwnd)).as_bool() }
}

fn settings_is_open() -> bool {
    let hwnd = SETTINGS_HWND.get();
    !hwnd.is_invalid() && unsafe { IsWindow(Some(hwnd)).as_bool() }
}

fn monitors_is_open() -> bool {
    let hwnd = MONITORS_HWND.get();
    !hwnd.is_invalid() && unsafe { IsWindow(Some(hwnd)).as_bool() }
}

fn languages_is_open() -> bool {
    let hwnd = LANGUAGES_HWND.get();
    !hwnd.is_invalid() && unsafe { IsWindow(Some(hwnd)).as_bool() }
}

fn cascade_is_open() -> bool {
    monitors_is_open() || languages_is_open()
}

fn destroy_tip() {
    TIP_HITS.with(|slot| slot.borrow_mut().clear());
    crate::tooltip::hide();
}

fn close_monitors_panel() {
    let hwnd = MONITORS_HWND.get();
    if !hwnd.is_invalid() {
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
        MONITORS_HWND.set(HWND(std::ptr::null_mut()));
    }
    MONITOR_HOVER.set(usize::MAX);
    MONITOR_HITS.set(Vec::new());
    if !languages_is_open() {
        SETTINGS_EXPANDED.set(false);
    }
}

fn close_languages_panel() {
    let hwnd = LANGUAGES_HWND.get();
    if !hwnd.is_invalid() {
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
        LANGUAGES_HWND.set(HWND(std::ptr::null_mut()));
    }
    LANGUAGE_HOVER.set(usize::MAX);
    LANGUAGE_HITS.set(Vec::new());
    if !monitors_is_open() {
        SETTINGS_EXPANDED.set(false);
    }
}

fn close_settings_panel() {
    close_monitors_panel();
    close_languages_panel();
    let hwnd = SETTINGS_HWND.get();
    if !hwnd.is_invalid() {
        unsafe {
            let _ = KillTimer(Some(hwnd), MONITORS_HOVER_TIMER);
            let _ = KillTimer(Some(hwnd), LANGUAGES_HOVER_TIMER);
            let _ = DestroyWindow(hwnd);
        }
        SETTINGS_HWND.set(HWND(std::ptr::null_mut()));
    }
    SETTINGS_HOVER.set(usize::MAX);
    SETTINGS_HITS.set(Vec::new());
    SETTINGS_ARMED.set(false);
    let parent = WINDOW.get();
    if !parent.is_invalid() {
        unsafe {
            let _ = KillTimer(Some(parent), SETTINGS_HOVER_TIMER);
            let _ = KillTimer(Some(parent), SETTINGS_CLOSE_TIMER);
            let _ = SetCapture(parent);
        }
    }
}

pub fn close() {
    let hwnd = WINDOW.get();
    if !hwnd.is_invalid() {
        destroy_edit(false);
        ROW_DRAG.with(|d| *d.borrow_mut() = None);
        finish_slide();
        INSERT_Y.set(-1);
        close_settings_panel();
        unsafe {
            let _ = KillTimer(Some(hwnd), OUTSIDE_TIMER);
            let _ = KillTimer(Some(hwnd), SETTINGS_HOVER_TIMER);
            let _ = KillTimer(Some(hwnd), SETTINGS_CLOSE_TIMER);
            if GetCapture() == hwnd {
                let _ = ReleaseCapture();
            }
            destroy_tip();
        }
        WINDOW.set(HWND(std::ptr::null_mut()));
        HOVER.set(usize::MAX);
        BUTTON_HOVER.set(None);
        destroy_picker();
        ACTION_TX.set(None);
        // Sink back towards the taskbar and fade out; the window keeps what it showed meanwhile.
        if let Some(view) = VIEW.with(|view| view.borrow_mut().take()) {
            finish_closing();
            CLOSING.with(|closing| *closing.borrow_mut() = Some((hwnd, view)));
        }
        crate::anim::fade_out(hwnd, 0, RISE.get() / 2, move || {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            crate::anim::layered_updates(hwnd, false);
            CLOSING.with(|closing| {
                let mut closing = closing.borrow_mut();
                if closing.as_ref().is_some_and(|(window, _)| *window == hwnd) {
                    *closing = None;
                }
            });
        });
        HITS.set(Vec::new());
    }
}

/// Close a dialog the way every window closes: it fades out (see `anim`), then goes.
fn close_dialog(window: HWND) {
    crate::anim::fade_out(window, 0, s(crate::anim::WINDOW_SINK), move || unsafe {
        let _ = DestroyWindow(window);
    });
}

/// Ends a fade-out still running (a new close needs the slot).
fn finish_closing() {
    if let Some((window, _)) = CLOSING.with(|closing| closing.borrow_mut().take()) {
        crate::anim::cancel(window);
        unsafe {
            let _ = DestroyWindow(window);
        }
        crate::anim::layered_updates(window, false);
    }
}

pub fn toggle(
    owner: HWND,
    anchor: POINT,
    readings: &[DeviceStatus],
    hidden: &BTreeSet<String>,
    low_battery: i32,
    settings: SettingsState,
    actions: mpsc::Sender<Action>,
) {
    if is_open() {
        close();
        return;
    }
    open(owner, anchor, readings, hidden, low_battery, settings, actions);
}

fn open(
    owner: HWND,
    anchor: POINT,
    readings: &[DeviceStatus],
    hidden: &BTreeSet<String>,
    low_battery: i32,
    settings: SettingsState,
    actions: mpsc::Sender<Action>,
) {
    unsafe {
        let instance = GetModuleHandleW(None).ok();
        let bg = CreateSolidBrush(COLORREF(theme().bg));
        let brand = crate::app_icon::load();
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW | CS_DROPSHADOW,
            lpfnWndProc: Some(flyout_proc),
            hInstance: instance.map(|h| h.into()).unwrap_or_default(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hIcon: brand,
            hIconSm: brand,
            hbrBackground: bg,
            lpszClassName: CLASS,
            ..Default::default()
        };
        let _ = RegisterClassExW(&class);
        let settings_class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS | CS_HREDRAW | CS_VREDRAW | CS_DROPSHADOW,
            lpfnWndProc: Some(settings_proc),
            hInstance: instance.map(|h| h.into()).unwrap_or_default(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hIcon: brand,
            hIconSm: brand,
            hbrBackground: bg,
            lpszClassName: SETTINGS_CLASS,
            ..Default::default()
        };
        let _ = RegisterClassExW(&settings_class);
        let monitors_class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS | CS_HREDRAW | CS_VREDRAW | CS_DROPSHADOW,
            lpfnWndProc: Some(monitors_proc),
            hInstance: instance.map(|h| h.into()).unwrap_or_default(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hIcon: brand,
            hIconSm: brand,
            hbrBackground: bg,
            lpszClassName: MONITORS_CLASS,
            ..Default::default()
        };
        let _ = RegisterClassExW(&monitors_class);
        let languages_class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS | CS_HREDRAW | CS_VREDRAW | CS_DROPSHADOW,
            lpfnWndProc: Some(languages_proc),
            hInstance: instance.map(|h| h.into()).unwrap_or_default(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hIcon: brand,
            hIconSm: brand,
            hbrBackground: bg,
            lpszClassName: LANGUAGES_CLASS,
            ..Default::default()
        };
        let _ = RegisterClassExW(&languages_class);
        // Strip anchor monitor — not the 0×0 controller HWND (wrong display on multi-mon).
        let dpi = dpi::effective_at_point(anchor);
        DPI.set(dpi);
        ACTION_TX.set(Some(actions));
        // Widget on the left → flyout opens rightward; on the right → leftward (tray side).
        let open_right = settings.cascade_open_right;
        OFFLINE_OPEN.set(settings.offline_open);
        LIGHTS_OPEN.set(settings.lights_open);
        LIST_SCROLL.set(0);
        EXPANDED.with(|set| *set.borrow_mut() = settings.expanded.clone());
        POINTER.set(gearbar::pointer::read());
        VIEW.with(|view| {
            *view.borrow_mut() =
                Some(View { readings: grouped(readings), hidden: hidden.clone(), low_battery, settings, audio: read_audio(readings) })
        });
        let audio = VIEW.with(|v| v.borrow().as_ref().map(|view| view.audio.clone()).unwrap_or_default());
        let (width, height) = flyout_size(anchor, readings, &audio);
        let (x, y) = place_on_monitor(anchor, width, height, open_right);
        // An app window, not a tool window: while the list is open, GearBar shows on the taskbar
        // as the active app.
        let title = wide("GearBar");
        let Ok(window) = CreateWindowExW(
            WS_EX_APPWINDOW | WS_EX_TOPMOST | WS_EX_LAYERED,
            CLASS,
            PCWSTR(title.as_ptr()),
            // The frames leave the boxes to type in alone.
            WS_POPUP | WS_CLIPCHILDREN,
            x,
            y,
            width,
            height,
            Some(owner),
            None,
            instance.map(|h| h.into()),
            None,
        ) else {
            return;
        };
        WINDOW.set(window);
        // Frames go on screen with their size and place in one step (no jumping while it folds).
        crate::anim::layered_updates(window, true);
        crate::app_icon::apply_to_window(window);
        apply_round_corners(window, width, height);
        crate::fluent::prepare_popup(window);
        crate::hover_card::hide();
        // Rise out of the taskbar and fade in like the Windows 11 flyouts (or drop from a top
        // taskbar). Started before showing, so the window never flashes at full opacity.
        let rise = if y < anchor.y { s(crate::anim::POPUP_RISE) } else { -s(crate::anim::POPUP_RISE) };
        RISE.set(rise);
        crate::anim::fade_in(window, 0, rise);
        // A layered window shows nothing until its first picture: give it one before it shows.
        paint(window, &VIEW.with(|v| v.borrow().clone()).expect("the view was just set"));
        let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
        let _ = SetWindowPos(window, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW);
        // The frame capture test shows the flyout without taking focus or the mouse.
        if !cfg!(test) || !PASSIVE.get() {
            let _ = SetForegroundWindow(window);
            let _ = SetCapture(window);
            let _ = SetTimer(Some(window), OUTSIDE_TIMER, 50, None);
        }
        let _ = InvalidateRect(Some(window), None, false);
    }
}

#[cfg(test)]
thread_local! {
    static PAINTS: Cell<u32> = const { Cell::new(0) };
}

thread_local! {
    /// Set by the frame capture test: `open` leaves focus, the mouse and outside clicks alone.
    static PASSIVE: Cell<bool> = const { Cell::new(false) };
}

fn content_height(readings: &[DeviceStatus], audio: &HashMap<String, DeviceAudio>) -> i32 {
    let rows: i32 = if readings.is_empty() {
        s(ROW)
    } else {
        let (offline, online): (Vec<&DeviceStatus>, Vec<&DeviceStatus>) =
            readings.iter().filter(|r| row_shown(r)).partition(|r| group_of(r) == OFFLINE_GROUP);
        online.iter().map(|r| row_height(audio, r)).sum::<i32>() + offline_shown(offline.iter().map(|r| row_height(audio, r)).sum())
    };
    s(HEADER) + group_count(readings) * s(GROUP_H) + rows + lights_height() + s(FOOTER)
}

/// The flyout's size; taller while the icon picker needs more room than the list gives it, but
/// never taller than the screen: the device list scrolls then.
fn flyout_size(anchor: POINT, readings: &[DeviceStatus], audio: &HashMap<String, DeviceAudio>) -> (i32, i32) {
    let (width, height) = natural_size(anchor, readings, audio);
    (width, height.min(max_flyout_height(anchor)))
}

/// The flyout's size with all of its content shown, before it is fitted to the monitor.
fn natural_size(anchor: POINT, readings: &[DeviceStatus], audio: &HashMap<String, DeviceAudio>) -> (i32, i32) {
    let width = content_width(anchor, readings, audio);
    let mut height = content_height(readings, audio);
    if let Some(top) = picker_key().and_then(|key| row_top_of(readings, audio, &key)) {
        let plate = kind_icon_rect(top);
        let card = picker_card_height(width);
        height = height.max(picker_top(plate, card, height) + card + s(PAIR_GAP));
    }
    (width, height)
}

/// The tallest the flyout gets: its monitor's work area, less the margins around popups.
fn max_flyout_height(anchor: POINT) -> i32 {
    let area = work_area_at(anchor);
    (area.bottom - area.top - 2 * 8).max(s(HEADER) + s(ROW) * 2 + s(FOOTER))
}

/// How far the device list can scroll in a flyout `client_h` tall.
fn max_list_scroll(client_h: i32) -> i32 {
    VIEW.with(|v| v.borrow().as_ref().map(|view| content_height(&view.readings, &view.audio))).map_or(0, |total| (total - client_h).max(0))
}

/// A device row, with its options under it while they are unfolded.
fn row_height(audio: &HashMap<String, DeviceAudio>, reading: &DeviceStatus) -> i32 {
    s(ROW) + (options_height(audio, reading) as f32 * unfolded_part(&reading.key)).round() as i32
}

/// How much of the options of the row `key` shows (0-1).
fn unfolded_part(key: &str) -> f32 {
    let shown = FOLD_ANIM.with(|anim| anim.borrow().as_ref().filter(|(k, _, _)| k == key).map(|(_, part, _)| *part));
    shown.unwrap_or(if expanded(key) { 1.0 } else { 0.0 })
}

/// The effect buttons of a light, from the first effects line down: where each is, where the
/// "Scenes" heading is if there are scenes, and the height of it all.
fn effect_buttons(light: &Light, width: i32) -> (Vec<(Effect, RECT)>, Option<i32>, i32) {
    let (scenes, plain): (Vec<Effect>, Vec<Effect>) = light.effects.iter().partition(|effect| effect.is_scene());
    let mut buttons = Vec::new();
    let mut place = |effects: &[Effect], top: i32| {
        // Four are two lines of two, so that longer names fit.
        let columns = if effects.len() == 4 { 2 } else { 3 };
        let button = (width - (columns - 1) * s(EFFECT_GAP)) / columns;
        for (i, &effect) in effects.iter().enumerate() {
            let left = (i as i32 % columns) * (button + s(EFFECT_GAP));
            let top = top + i as i32 / columns * s(EFFECT_LINE);
            buttons.push((effect, RECT { left, top, right: left + button, bottom: top + s(PILL_H) }));
        }
        top + (effects.len() as i32 + columns - 1) / columns * s(EFFECT_LINE)
    };
    let end = place(&plain, 0);
    if scenes.is_empty() {
        return (buttons, None, end);
    }
    let end = place(&scenes, end + s(SCENES_H));
    let heading = buttons.iter().find(|(effect, _)| effect.is_scene()).map(|(_, rect)| rect.top - s(SCENES_H));
    (buttons, heading, end)
}

/// A light's options: brightness, any colour, ready colours, effects.
fn light_options_height(light: &Light) -> i32 {
    3 * s(AUDIO_ROW) + effect_buttons(light, s(MIN_WIDTH)).2 + s(EFFECTS_END)
}

fn light_row_height(light: &Light) -> i32 {
    s(ROW) + (light_options_height(light) as f32 * unfolded_part(&light.key)).round() as i32
}

/// The rows of the "Lighting" section: all lights at once, then each.
fn light_rows() -> Vec<Light> {
    LIGHTS.with(|l| {
        let lights = l.borrow();
        let all = lighting::all_row(&lights).map(|row| Light { name: tr("All lights"), ..row });
        all.into_iter().chain(lights.iter().cloned()).collect()
    })
}

/// The whole "Lighting" section: its header and rows; nothing without lights.
fn lights_height() -> i32 {
    let rows = light_rows();
    if rows.is_empty() { 0 } else { s(GROUP_H) + lights_shown(rows.iter().map(light_row_height).sum()) }
}

/// How much of the "Lighting" rows' height shows: all, nothing, or part while they fold.
fn lights_shown(rows: i32) -> i32 {
    let part = LIGHTS_ANIM.get().unwrap_or(if LIGHTS_OPEN.get() { 1.0 } else { 0.0 });
    (rows as f32 * part).round() as i32
}

/// Whether the device has options to unfold: the headphones / microphone buttons, the mouse's.
fn has_options(audio: &HashMap<String, DeviceAudio>, reading: &DeviceStatus) -> bool {
    options_height(audio, reading) > 0
}

/// Height of a device's options: a line of sound buttons, two lines of mouse settings, a line
/// with "Turn off" / "Disconnect" and "Remove".
fn options_height(audio: &HashMap<String, DeviceAudio>, reading: &DeviceStatus) -> i32 {
    let sound = if audio.contains_key(&reading.key) { s(AUDIO_ROW) } else { 0 };
    let mouse = if is_mouse(reading) { 2 * s(AUDIO_ROW) } else { 0 };
    let link = if can_disconnect(reading) { s(AUDIO_ROW) } else { 0 };
    sound + mouse + link
}

/// Whether GearBar can end the device's link: it is on, over Classic Bluetooth, with a known
/// address.
fn can_disconnect(reading: &DeviceStatus) -> bool {
    reading.bt_address.is_some() && device_online(reading)
}

fn is_mouse(reading: &DeviceStatus) -> bool {
    reading.kind == gearbar::device::DeviceKind::Mouse
}

fn expanded(key: &str) -> bool {
    EXPANDED.with(|set| set.borrow().contains(key))
}

/// The device icon's hit area (its plate, a grid step around it).
fn kind_icon_rect(row_top: i32) -> RECT {
    let icon = s(DEVICE_ICON);
    let top = row_top + (s(ROW) - icon) / 2 - s(PAIR_GAP);
    RECT { left: s(PAD) - s(PAIR_GAP), top, right: s(PAD) + icon + s(PAIR_GAP), bottom: top + icon + 2 * s(PAIR_GAP) }
}

/// The list's sections, in this order, like Windows' Bluetooth & devices page; devices that are
/// asleep or off go to the last one, which folds.
const GROUPS: [&str; 5] = ["Audio", "Mice and keyboards", "Game controllers", "Other devices", "Disconnected devices"];
const OFFLINE_GROUP: usize = 4;

fn device_online(reading: &DeviceStatus) -> bool {
    reading.connected && !reading.asleep
}

/// Whether the device's row is shown (the "Disconnected devices" section may be folded).
fn row_shown(reading: &DeviceStatus) -> bool {
    group_of(reading) != OFFLINE_GROUP || OFFLINE_OPEN.get() || OFFLINE_ANIM.get().is_some()
}

/// How much of the "Disconnected devices" rows' height shows: all, or part while it folds.
fn offline_shown(rows: i32) -> i32 {
    OFFLINE_ANIM.get().map_or(rows, |part| (rows as f32 * part).round() as i32)
}

fn group_of(reading: &DeviceStatus) -> usize {
    use gearbar::device::DeviceKind::*;
    if !device_online(reading) {
        return OFFLINE_GROUP;
    }
    match reading.kind {
        Headset | Earbuds | Speaker | Microphone => 0,
        Mouse | Keyboard => 1,
        Gamepad => 2,
        Phone | Other => 3,
    }
}

/// The devices sorted into their sections; inside one the user's order is kept.
fn grouped(readings: &[DeviceStatus]) -> Vec<DeviceStatus> {
    let mut out = readings.to_vec();
    out.sort_by_key(group_of);
    out
}

fn group_count(readings: &[DeviceStatus]) -> i32 {
    readings.iter().map(group_of).collect::<BTreeSet<_>>().len() as i32
}

/// Indices of the section the device at `index` belongs to (a drag stays inside it).
fn group_range(readings: &[DeviceStatus], index: usize) -> (usize, usize) {
    let group = readings.get(index).map(group_of);
    let first = readings.iter().position(|r| Some(group_of(r)) == group).unwrap_or(0);
    let last = readings.iter().rposition(|r| Some(group_of(r)) == group).unwrap_or(index);
    (first, last)
}

fn audio_owner(reading: &DeviceStatus) -> audio::Owner {
    audio::Owner { key: reading.key.clone(), hw: reading.hw }
}

/// Headphones / microphone state of `readings`, as Windows has it right now.
fn read_audio(readings: &[DeviceStatus]) -> HashMap<String, DeviceAudio> {
    let owners: Vec<audio::Owner> = readings.iter().map(audio_owner).collect();
    audio::snapshot(&owners)
}

/// A colour made for the flyout's background, moved by as much as `surface` differs from it (a
/// button on a hovered row: a step lighter, like the row).
fn on_surface(color: u32, surface: u32) -> u32 {
    let base = theme().bg;
    let ch = |c: u32, shift: u32| ((c >> shift) & 0xFF) as i32;
    let mix = |shift: u32| ((ch(color, shift) + ch(surface, shift) - ch(base, shift)).clamp(0, 255) as u32) << shift;
    mix(0) | mix(8) | mix(16)
}

/// `a` moved `t` of the way to `b` (0x00BBGGRR colours).
fn blend(a: u32, b: u32, t: f32) -> u32 {
    let ch = |c: u32, shift: u32| ((c >> shift) & 0xFF) as f32;
    let mix = |shift: u32| ((ch(a, shift) + (ch(b, shift) - ch(a, shift)) * t).round() as u32) << shift;
    mix(0) | mix(8) | mix(16)
}

fn output_label(reading: &DeviceStatus) -> String {
    if reading.icon().sound_output() == Icon::Speaker { tr("Speaker") } else { tr("Headphones") }
}

/// Width of a headphones / microphone pair: mute button [gap icon gap label gap], then the square
/// "Don't allow" button.
fn pill_width(label_w: i32) -> i32 {
    3 * s(ICON_TEXT_GAP) + s(EYE_SIZE) + label_w + s(PAIR_GAP) + allow_width()
}

/// The "Don't allow" button: an icon button, the same square as the header's pin and close.
fn allow_width() -> i32 {
    s(PILL_H)
}

fn strip_shown(hidden: &BTreeSet<String>, key: &str) -> bool {
    if key == "system:battery" { hidden.contains("system:battery-opt-in") } else { !hidden.contains(key) }
}

fn content_width(anchor: POINT, readings: &[DeviceStatus], audio: &HashMap<String, DeviceAudio>) -> i32 {
    let area = work_area_at(anchor);
    let max_client = ((area.right - area.left) - 24).max(s(MIN_WIDTH));
    // Left pad + icon + gap | name… pencil · eye · battery (equal gaps) + right pad
    let fixed = text_column()
        + s(EYE_GAP) + s(EYE_SIZE) // pencil
        + s(EYE_GAP) + s(EYE_SIZE) // eye
        + s(EYE_GAP) + battery_width() + s(PAD);
    unsafe {
        let hdc = GetDC(None);
        // Match paint() fonts: title for device names, body for footer labels.
        let title = ui_fonts::ui_semibold(-s(15));
        let body = ui_fonts::ui_regular(-s(13));
        let _ = SelectObject(hdc, title.into());
        let mut device_longest = measure_text(hdc, "GearBar");
        for reading in readings {
            // Small breathing room only — LOW chip uses name budget / ellipsis when present.
            device_longest = device_longest.max(measure_text(hdc, &reading.name) + s(8));
        }
        // Footer segments are painted side-by-side with unclipped glyphs; width must
        // cover the full label sum or mint text overlaps across segment dividers.
        let _ = SelectObject(hdc, body.into());
        let footer_labels = [tr("Refresh devices"), tr("Add wireless device"), tr("Settings")];
        // Buttons sized to their content, the space between them at least one gap.
        let (left_margin, right_margin) = footer_margins();
        let mut footer_need = left_margin + right_margin + 2 * s(ICON_TEXT_GAP);
        for label in &footer_labels {
            footer_need += footer_button_width(measure_text(hdc, label));
        }
        // Headphones and microphone pills side by side under the name.
        let mut audio_need = 0;
        for reading in readings.iter().filter(|r| audio.contains_key(&r.key)) {
            let pills =
                pill_width(measure_text(hdc, &output_label(reading))) + s(PILL_GAP) + pill_width(measure_text(hdc, &tr("Microphone")));
            audio_need = audio_need.max(s(PAD) + pills + s(PAD));
        }
        // Lights: icon, name, chevron and switch.
        let _ = SelectObject(hdc, title.into());
        let light_need = light_rows()
            .iter()
            .map(|light| measure_text(hdc, &light.name))
            .max()
            .map_or(0, |name| text_column() + name + s(EYE_GAP) + s(EYE_SIZE) + s(EYE_GAP) + s(40) + s(PAD));
        let _ = SelectObject(hdc, body.into());
        // The icon picker's "Detect automatically" button: icon and label with a gap either side.
        let picker_need = 2 * s(PAD) + 2 * s(PICKER_INSET) + footer_button_width(measure_text(hdc, &tr("Detect automatically")));
        let _ = DeleteObject(title.into());
        let _ = DeleteObject(body.into());
        let _ = ReleaseDC(None, hdc);
        let device_need = fixed + device_longest;
        let want = device_need.max(footer_need).max(audio_need).max(light_need).max(picker_need).max(s(MIN_WIDTH));
        want.min(max_client).max(s(280))
    }
}

fn measure_text(hdc: HDC, text: &str) -> i32 {
    unsafe {
        let wide_text = wide(text);
        let mut size = SIZE::default();
        let _ = GetTextExtentPoint32W(hdc, &wide_text, &mut size);
        size.cx
    }
}

/// Round corners via DWM and enable system drop shadow.
/// Avoid `SetWindowRgn` — it suppresses DWM/CS soft shadows on the popup.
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
        // Clear any prior region clip so the system shadow can show.
        let _ = SetWindowRgn(window, None, true);
    }
}

/// Start a standard caption drag (title-bar move) for borderless popups.
fn begin_caption_drag(window: HWND) {
    unsafe {
        let _ = ReleaseCapture();
        let _ = SendMessageW(window, WM_NCLBUTTONDOWN, Some(WPARAM(HTCAPTION as usize)), Some(LPARAM(0)));
    }
}

fn point_in_header(point: POINT) -> bool {
    point.y >= 0 && point.y < s(HEADER)
}

fn is_low(reading: &DeviceStatus, threshold: i32) -> bool {
    reading.connected && !reading.asleep && !reading.charging && reading.percent >= 0 && reading.percent <= threshold.max(25)
}

fn percent_color(reading: &DeviceStatus) -> [u8; 3] {
    // Monochrome like the Windows battery flyout; yellow when draining low, red when nearly empty.
    let palette = theme();
    let gray = |c: u32| [(c & 0xff) as u8, ((c >> 8) & 0xff) as u8, ((c >> 16) & 0xff) as u8];
    if reading.asleep || !reading.connected {
        gray(palette.icon_muted)
    } else {
        crate::theme::level_rgb(reading.percent, reading.charging, palette.light).unwrap_or(gray(palette.icon))
    }
}

fn status_line(reading: &DeviceStatus, low: bool) -> String {
    let hist = history::load(&reading.key);
    let eta = estimate::time_left_label(&hist, reading.percent, reading.charging || reading.full, reading.connected, reading.asleep);
    if reading.charging || reading.full {
        return eta; // "Charging"
    }
    if !reading.connected && !reading.asleep {
        return eta; // "disconnected"
    }
    if reading.asleep {
        return eta;
    }
    let base = if low { tr("Low battery") } else { tr("On battery") };
    format!("{base} · {eta}")
}

fn icon_font(size: i32) -> HFONT {
    // Kept for call-site compatibility; drawing uses embedded SVG masks via `icons::draw`.
    ui_fonts::icons(-size)
}

fn fit_name(hdc: HDC, name: &str, max_w: i32) -> String {
    if max_w <= 0 {
        return String::new();
    }
    unsafe {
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

/// Work area of the monitor that contains `point` (not primary-only SPI_GETWORKAREA).
fn work_area_at(point: POINT) -> RECT {
    unsafe {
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

/// Place a popup entirely inside the anchor monitor work area.
/// `open_right`: grow to the right of the strip (widget on left); otherwise grow left (tray side).
fn place_on_monitor(anchor: POINT, width: i32, height: i32, open_right: bool) -> (i32, i32) {
    let area = work_area_at(anchor);
    let margin = 8;
    let max_x = (area.right - margin - width).max(area.left + margin);
    let max_y = (area.bottom - margin - height).max(area.top + margin);
    let mut x = if open_right { anchor.x - s(40) } else { anchor.x - width + s(40) };
    let mut y = anchor.y - height - s(8);
    // Flip horizontally when the preferred side would leave the work area.
    if open_right && x + width > area.right - margin {
        x = anchor.x - width + s(40);
    } else if !open_right && x < area.left + margin {
        x = anchor.x - s(40);
    }
    x = x.clamp(area.left + margin, max_x);
    y = y.clamp(area.top + margin, max_y);
    (x, y)
}

/// Place a cascade beside `parent`. Prefer right when the strip is on the left (and vice versa).
/// Keep fully inside that monitor's work area — never spill off-screen.
fn place_beside(parent: RECT, width: i32, height: i32, align_y: i32, prefer_right: bool) -> (i32, i32) {
    let area = work_area_at(POINT { x: (parent.left + parent.right) / 2, y: (parent.top + parent.bottom) / 2 });
    let margin = 8;
    let gap = s(CASCADE_GAP);
    let max_x = (area.right - margin - width).max(area.left + margin);
    let max_y = (area.bottom - margin - height).max(area.top + margin);
    // Leave a real gap so CS_DROPSHADOW / elevation can separate panels (no 1px overlap).
    let left_of = parent.left - width - gap;
    let right_of = parent.right + gap;
    let mut x = if prefer_right { right_of } else { left_of };
    let fits = |candidate: i32| candidate >= area.left + margin && candidate + width <= area.right - margin;
    if !fits(x) {
        let alt = if prefer_right { left_of } else { right_of };
        if fits(alt) {
            x = alt;
        }
    }
    x = x.clamp(area.left + margin, max_x);
    // Keep the cascade top-aligned with the trigger row; only shift up if it would spill past the work area.
    let mut y = align_y;
    if y + height > area.bottom - margin {
        y = area.bottom - margin - height;
    }
    y = y.clamp(area.top + margin, max_y);
    (x, y)
}

fn cascade_prefer_right() -> bool {
    VIEW.with(|v| v.borrow().as_ref().map(|view| view.settings.cascade_open_right).unwrap_or(false))
}

/// Settings cascade rows: item, label, checked, expandable, is_check, enabled, accent (mint).
type SettingsRow = (SettingsItem, String, bool, bool, bool, bool, bool);

fn settings_rows(view: &View) -> Vec<SettingsRow> {
    let settings = &view.settings;
    let low_label = format!("{}: {}%", tr("Low Battery Notification"), view.low_battery);
    let update_label = if settings.update_ready { tr("Install update") } else { tr("Check for updates...") };
    vec![
        (SettingsItem::ShowWidgetOn, tr("Show widget on"), false, true, false, true, false),
        (SettingsItem::ToggleWidget, tr("Show on the taskbar"), settings.widget, false, true, true, false),
        (SettingsItem::ToggleStartup, tr("Start with Windows"), settings.startup, false, true, true, false),
        (SettingsItem::ToggleLight, tr("Light mode"), settings.light, false, true, true, false),
        (SettingsItem::ToggleOffline, tr("Show offline devices on the taskbar"), settings.show_offline, false, true, true, false),
        (SettingsItem::CycleLowBattery, low_label, false, false, false, true, true),
        (SettingsItem::CopyDeviceReport, tr("Copy device report"), false, false, false, !settings.busy, false),
        (SettingsItem::ShowLanguage, tr("Language"), false, true, false, true, false),
        (SettingsItem::CheckUpdates, update_label, false, false, false, !settings.busy, false),
        (SettingsItem::Exit, tr("Exit"), false, false, false, true, false),
    ]
}

/// TextOut y for a label in a settings / menu row starting at `row_top` (font already selected).
fn action_text_y(hdc: HDC, row_top: i32) -> i32 {
    ui_fonts::cap_centered_y(hdc, row_top + s(ACTION) / 2)
}

fn settings_panel_height() -> i32 {
    // One row per settings entry, flush with the panel edges (no extra top/bottom pad); the
    // Windows 11 style adds a menu inset above and below.
    let rows = VIEW.with(|v| v.borrow().as_ref().map(|view| settings_rows(view).len())).unwrap_or(0) as i32;
    rows * s(ACTION) + 2 * menu_inset()
}

/// Windows 11 menus keep a 4 px band above the first and below the last item.
fn menu_inset() -> i32 {
    s(4)
}

/// Wide enough for the longest label plus its ✓ (or switch) and chevron, never below the
/// classic width (long translations used to run under the check mark).
fn settings_panel_width() -> i32 {
    let Some(view) = VIEW.with(|v| v.borrow().clone()) else { return s(SETTINGS_WIDTH) };
    let trailing = s(16) + s(40);
    unsafe {
        let hdc = GetDC(None);
        let body = ui_fonts::ui_regular(-s(13));
        let old = SelectObject(hdc, body.into());
        let longest = settings_rows(&view).iter().map(|row| measure_text(hdc, &row.1)).max().unwrap_or(0);
        let _ = SelectObject(hdc, old);
        let _ = DeleteObject(body.into());
        let _ = ReleaseDC(None, hdc);
        (s(PAD) + longest + trailing + s(PAD)).max(s(SETTINGS_WIDTH))
    }
}

fn monitors_panel_height(monitor_count: usize) -> i32 {
    // One grid row per display (Display N | Left | Right | None).
    monitor_count.max(1) as i32 * s(ACTION) + 2 * menu_inset()
}

fn monitors_panel_width() -> i32 {
    // Label column + three equal place cells (min) + trailing inset.
    // Keep at least as wide as the prior cascade so the panel does not shrink.
    (s(PLACE_LABEL_MIN) + s(PLACE_CELL_W) * 3 + s(PLACE_RIGHT_PAD)).max(s(SETTINGS_WIDTH + 36))
}

fn languages_panel_height(choice_count: usize) -> i32 {
    choice_count.max(1) as i32 * s(ACTION) + 2 * menu_inset()
}

fn languages_panel_width() -> i32 {
    s(SETTINGS_WIDTH)
}

fn paint(window: HWND, view: &View) {
    paint_placed(window, view, None);
}

/// Paints the flyout; with `place` (left, top, width, height) it also moves and sizes it. The
/// frame is drawn first and the window takes its new size only right before the frame goes on
/// screen, so the compositor never shows new content in the old size (rows sliding under the
/// command bar) or the old content in the new one.
fn paint_placed(window: HWND, view: &View, place: Option<(i32, i32, i32, i32)>) {
    unsafe {
        let mut client = RECT::default();
        match place {
            Some((_, _, width, height)) => client = RECT { left: 0, top: 0, right: width, bottom: height },
            None => {
                if GetClientRect(window, &mut client).is_err() {
                    return;
                }
            }
        }
        let memory = CreateCompatibleDC(None);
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
            return;
        };
        let previous = SelectObject(memory, bitmap.into());
        let (hits, tips) = render(memory, client, view);
        if use_layered_updates(window) {
            crate::fluent::prepare_alpha(window, bits, client.right, client.bottom);
            crate::anim::present_layered(window, memory, place.map(|(x, y, _, _)| POINT { x, y }), client.right, client.bottom);
            HITS.set(hits);
            place_search_edit(window);
            sync_tips(window, &tips);
            let _ = ValidateRect(Some(window), None);
            let _ = SelectObject(memory, previous);
            let _ = DeleteObject(bitmap.into());
            let _ = DeleteDC(memory);
            return;
        }
        if let Some((left, top, width, height)) = place {
            let _ = SetWindowPos(window, Some(HWND_TOPMOST), left, top, width, height, SWP_NOACTIVATE | SWP_NOCOPYBITS | SWP_NOREDRAW);
        }
        let hdc = GetDC(Some(window));
        HITS.set(hits);
        place_search_edit(window);
        sync_tips(window, &tips);

        // The search box inside its outline, like the EDIT in it.
        let solid = PICKER_SEARCH.get().map(|r| RECT { left: r.left + 1, top: r.top + 1, right: r.right - 1, bottom: r.bottom - 1 });
        crate::fluent::present_around(window, hdc, memory, bits, client.right, client.bottom, solid);
        let _ = ReleaseDC(Some(window), hdc);
        // What is on screen is this frame: drop the repaint the resize asked for.
        let _ = ValidateRect(Some(window), None);
        let _ = SelectObject(memory, previous);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(memory);
    }
}

/// Whether the flyout shows its frames through `UpdateLayeredWindow` (see `anim::layered_updates`),
/// switching it over when that changes. It does while no child window shows: a system EDIT (the
/// rename box, the icon search) is not drawn in such a window, so the flyout paints meanwhile.
fn use_layered_updates(window: HWND) -> bool {
    let child_shown = unsafe {
        let mut child = GetWindow(window, GW_CHILD).ok();
        let mut shown = false;
        while let Some(c) = child.filter(|c| !c.is_invalid()) {
            if IsWindowVisible(c).as_bool() {
                shown = true;
                break;
            }
            child = GetWindow(c, GW_HWNDNEXT).ok();
        }
        shown
    };
    let layered = crate::anim::layered_opacity(window).is_some();
    if child_shown == layered {
        unsafe {
            let ex = GetWindowLongPtrW(window, GWL_EXSTYLE);
            // Dropping the layered style resets how the window shows: painted, or (set again) by
            // `UpdateLayeredWindow`.
            SetWindowLongPtrW(window, GWL_EXSTYLE, ex & !(WS_EX_LAYERED.0 as isize));
            crate::anim::layered_updates(window, !child_shown);
            if !child_shown {
                SetWindowLongPtrW(window, GWL_EXSTYLE, ex | WS_EX_LAYERED.0 as isize);
            } else if let Ok(child) = GetWindow(window, GW_CHILD) {
                // What it has drawn so far went with the layered picture.
                let _ = InvalidateRect(Some(child), None, true);
            }
        }
    }
    !child_shown
}

/// Draws the flyout into `memory` (a DC holding a `client`-sized bitmap) and returns where its
/// rows and tooltips are.
fn render(memory: HDC, client: RECT, view: &View) -> (Vec<RowHit>, Vec<TipHit>) {
    let (readings, hidden, low_battery, audio) = (&view.readings[..], &view.hidden, view.low_battery, &view.audio);
    let custom_icons = &view.settings.custom_icons;
    let picker_key = picker_key();
    unsafe {
        let bg = CreateSolidBrush(COLORREF(theme().bg));
        let _ = FillRect(memory, &client, bg);
        let _ = DeleteObject(bg.into());

        let title = ui_fonts::ui_semibold(-s(15));
        let body = ui_fonts::ui_regular(-s(13));
        let pct_font = ui_fonts::ui_bold(-s(20));
        let chip_font = ui_fonts::ui_semibold(-s(11));
        let icons = icon_font(s(16));
        let icons_sm = icon_font(s(14));
        SetBkMode(memory, TRANSPARENT);

        let mut hits = Vec::new();
        let mut tips = Vec::new();
        let hover = HOVER.get();
        let editing_key = EDIT.with(|e| e.borrow().as_ref().map(|edit| edit.key.clone()));
        let active_drag = ROW_DRAG
            .with(|d| d.borrow().as_ref().filter(|drag| drag.active).map(|drag| (drag.key.clone(), drag.cursor, drag.grab_offset_y)));
        let drag_key = active_drag.as_ref().map(|(key, _, _)| key.clone());

        draw_header(memory, title, icons, client.right, &mut hits, &mut tips);

        // A list taller than the flyout scrolls between the header and the command bar.
        let total = content_height(readings, audio);
        let overflow = total > client.bottom;
        let scroll = if overflow { LIST_SCROLL.get().clamp(0, total - client.bottom) } else { 0 };
        LIST_SCROLL.set(scroll);
        let list_top = s(HEADER);
        let view_bottom = if overflow { client.bottom - s(FOOTER) } else { client.bottom };
        let first_hit = hits.len();
        let first_tip = tips.len();
        let list_clip = SaveDC(memory);
        let _ = IntersectClipRect(memory, 0, list_top, client.right, view_bottom);
        let mut y = list_top - scroll;
        let mut drag_reading: Option<(DeviceStatus, bool, bool)> = None;
        if readings.is_empty() {
            let _ = SelectObject(memory, body.into());
            SetTextColor(memory, COLORREF(theme().text_muted));
            let text = wide(&tr("No devices found"));
            let _ = TextOutW(memory, s(PAD), ui_fonts::cap_centered_y(memory, y + s(ROW) / 2), &text);
            hits.push(RowHit {
                top: y,
                bottom: y + s(ROW),
                left: 0,
                right: 0,
                action: None,
                device_key: None,
                eye: None,
                pencil: None,
                chrome: None,
                hoverable: false,
                audio: Vec::new(),
                kind_icon: None,
                fold: None,
                options: Vec::new(),
                light: None,
            });
            y += s(ROW);
        }
        let group_font = ui_fonts::ui_semibold(-s(13));
        let mut previous_group = None;
        let mut picker_at: Option<(RECT, DeviceStatus)> = None;
        // While "Disconnected devices" folds or unfolds, its rows show only down to here.
        let mut offline_clip: Option<(i32, i32)> = None;
        let mut lights_drawn = false;
        for (index, reading) in readings.iter().enumerate() {
            let group = group_of(reading);
            if previous_group != Some(group) {
                previous_group = Some(group);
                // "Lighting" goes between the devices in use and "Disconnected devices".
                if group == OFFLINE_GROUP {
                    y = draw_lights(memory, title, body, group_font, y, client.right, hover, &mut hits, &mut tips);
                    lights_drawn = true;
                }
                if group == OFFLINE_GROUP && OFFLINE_ANIM.get().is_some() {
                    let start = y + s(GROUP_H);
                    let rows: i32 = readings.iter().filter(|r| group_of(r) == OFFLINE_GROUP).map(|r| row_height(audio, r)).sum();
                    let saved = SaveDC(memory);
                    let _ = IntersectClipRect(memory, 0, 0, client.right, start + offline_shown(rows));
                    offline_clip = Some((saved, start + offline_shown(rows)));
                }
                if group == OFFLINE_GROUP {
                    // A button over the whole width: folds and unfolds the section.
                    if hover == hits.len() {
                        fill_hover(memory, y, s(GROUP_H), client.right);
                    }
                    let count = readings.iter().filter(|r| group_of(r) == OFFLINE_GROUP).count();
                    draw_fold_header(memory, group_font, y, client.right, &tr(GROUPS[group]), count, OFFLINE_OPEN.get());
                    hits.push(RowHit {
                        top: y,
                        bottom: y + s(GROUP_H),
                        left: 0,
                        right: 0,
                        action: None,
                        device_key: None,
                        eye: None,
                        pencil: None,
                        chrome: Some(ChromeHit::FoldOffline),
                        hoverable: true,
                        audio: Vec::new(),
                        kind_icon: None,
                        fold: None,
                        options: Vec::new(),
                        light: None,
                    });
                } else {
                    draw_group_header(memory, group_font, y, &tr(GROUPS[group]));
                }
                y += s(GROUP_H);
            }
            if !row_shown(reading) {
                continue;
            }
            let row_index = hits.len();
            let is_edit = editing_key.as_ref() == Some(&reading.key);
            let is_drag = drag_key.as_ref() == Some(&reading.key);
            let shown = strip_shown(hidden, &reading.key);
            let low = is_low(reading, low_battery);
            let row_h = row_height(audio, reading);
            let device_audio = audio.get(&reading.key);
            let mut audio_hits = Vec::new();
            let mut option_hits = Vec::new();
            let mut kind_icon = None;
            let fold_state = has_options(audio, reading).then(|| expanded(&reading.key));
            let (eye, pencil, battery_tip, fold) = if is_drag {
                // Leave a dim insert hole; the real row is painted floating under the cursor.
                fill_drag_placeholder(memory, y, row_h, client.right);
                drag_reading = Some((reading.clone(), shown, low));
                (None, None, None, None)
            } else {
                if hover == row_index {
                    fill_hover(memory, y, row_h, client.right);
                }
                if fold_state == Some(true) && row_h > s(ROW) {
                    let surface = if hover == row_index { theme().hover } else { theme().bg };
                    let mut line = y + s(ROW);
                    // While they fold or unfold, the options show only as far as the row reaches.
                    let saved = SaveDC(memory);
                    let _ = IntersectClipRect(memory, 0, y, client.right, y + row_h);
                    if let Some(device_audio) = device_audio {
                        audio_hits =
                            draw_audio_row(memory, body, line, reading, client.right, device_audio, BUTTON_HOVER.get(), surface, &mut tips);
                        line += s(AUDIO_ROW);
                    }
                    if is_mouse(reading) {
                        option_hits = draw_mouse_options(memory, body, line, client.right, BUTTON_HOVER.get(), surface, &mut tips);
                        line += 2 * s(AUDIO_ROW);
                    }
                    if can_disconnect(reading) {
                        option_hits.extend(draw_bluetooth_row(
                            memory,
                            body,
                            line,
                            client.right,
                            reading,
                            BUTTON_HOVER.get(),
                            surface,
                            &mut tips,
                        ));
                    }
                    let _ = RestoreDC(memory, saved);
                    audio_hits.retain(|hit| hit.rect.bottom <= y + row_h);
                    option_hits.retain(|hit| hit.rect().bottom <= y + row_h);
                    tips.retain(|tip| tip.rect.top < y + row_h || tip.rect.bottom <= y + s(ROW));
                }
                let plate = kind_icon_rect(y);
                let picking = picker_key.as_ref() == Some(&reading.key);
                if picking {
                    picker_at = Some((plate, reading.clone()));
                }
                // Hovered (or its picker open), the icon shows it is a button: the audio buttons'
                // hover fill and outline, a step off what lies under them.
                if picking || BUTTON_HOVER.get() == Some(plate) {
                    let surface = if hover == row_index { theme().hover } else { theme().bg };
                    crate::fluent::outline_round(
                        memory,
                        plate,
                        s(4),
                        on_surface(theme().card_hover, surface),
                        on_surface(theme().divider, surface),
                    );
                }
                kind_icon = Some(plate);
                tips.push(TipHit { rect: plate, tip: tr("Change icon") });
                draw_device(
                    memory,
                    title,
                    body,
                    pct_font,
                    chip_font,
                    icons,
                    icons_sm,
                    y,
                    client.right,
                    reading,
                    shown,
                    is_edit,
                    low,
                    fold_state,
                )
            };
            if let Some(rect) = fold {
                tips.push(TipHit { rect, tip: if fold_state == Some(true) { tr("Hide options") } else { tr("Show options") } });
            }
            if let Some(rect) = pencil {
                tips.push(TipHit { rect, tip: if is_edit { tr("Save") } else { tr("Rename") } });
            }
            if let Some(rect) = eye {
                tips.push(TipHit {
                    rect,
                    tip: if is_edit {
                        tr("Cancel")
                    } else if shown {
                        tr("Hide from taskbar")
                    } else {
                        tr("Show on taskbar")
                    },
                });
            }
            if let Some((rect, tip)) = battery_tip {
                tips.push(TipHit { rect, tip });
            }
            hits.push(RowHit {
                top: y,
                bottom: y + row_h,
                left: 0,
                right: 0,
                action: None,
                device_key: Some(reading.key.clone()),
                eye,
                pencil,
                chrome: None,
                hoverable: !is_drag,
                audio: audio_hits,
                kind_icon,
                fold,
                options: option_hits,
                light: None,
            });
            let _ = index;
            y += row_h;
        }
        if let Some((saved, bottom)) = offline_clip {
            let _ = RestoreDC(memory, saved);
            y = bottom;
            hits.retain(|hit| hit.top < bottom);
            tips.retain(|tip| tip.rect.top < bottom);
        }
        if !lights_drawn {
            y = draw_lights(memory, title, body, group_font, y, client.right, hover, &mut hits, &mut tips);
        }
        let _ = RestoreDC(memory, list_clip);
        // Rows scrolled out of sight keep their places in the list (hover goes by index) but
        // can no longer be hit; their tooltips go.
        for hit in &mut hits[first_hit..] {
            hit.top = hit.top.clamp(list_top, view_bottom);
            hit.bottom = hit.bottom.clamp(list_top, view_bottom);
        }
        let mut index = 0;
        tips.retain(|tip| {
            index += 1;
            index <= first_tip || (tip.rect.top >= list_top && tip.rect.bottom <= view_bottom)
        });
        let list_bottom = y.min(view_bottom);

        // Overlay scroll indicator (Windows 11 style) while the list does not fit.
        if overflow {
            let track_top = list_top + s(4);
            let track = (view_bottom - s(4) - track_top).max(1);
            let content = total - s(HEADER) - s(FOOTER);
            let thumb = (track * (view_bottom - list_top) / content.max(1)).max(s(24)).min(track);
            let range = (total - client.bottom).max(1);
            let top = track_top + (track - thumb) * scroll.min(range) / range;
            let bar = RECT { left: client.right - s(6), top, right: client.right - s(3), bottom: top + thumb };
            crate::fluent::fill_round(memory, bar, s(2), theme().text_muted);
        }

        draw_footer(memory, body, icons_sm, if overflow { view_bottom } else { y }, client.right, &mut hits, hover);

        // Floating lifted row follows the pointer (taskbar-style drag).
        if let (Some((_, cursor, grab_offset)), Some((reading, shown, low))) = (active_drag.as_ref(), drag_reading.as_ref()) {
            let row_h = row_height(audio, reading);
            let max_y = (list_bottom - row_h).max(list_top);
            let float_y = (cursor.y - grab_offset).clamp(list_top, max_y);
            draw_floating_drag_row(
                memory,
                title,
                body,
                pct_font,
                chip_font,
                icons,
                icons_sm,
                float_y,
                client.right,
                reading,
                *shown,
                *low,
                audio.get(&reading.key),
            );
        }

        // The icon picker floats over everything else.
        let mut picks = Vec::new();
        let mut card = None;
        let mut search = None;
        if let Some((plate, reading)) = picker_at {
            let layout = picker_layout(plate, client.right, client.bottom);
            let query = PICKER.with(|p| p.borrow().as_ref().map(|picker| picker.query.clone()).unwrap_or_default());
            let custom = custom_icons.contains(&reading.key);
            // Unfolding or folding: only the part of the card next to the icon shows.
            let saved = PICKER_ANIM.get().map(|(part, _)| {
                let card = layout.card;
                let shown = ((card.bottom - card.top) as f32 * part).round() as i32;
                let saved = SaveDC(memory);
                if card.top >= plate.bottom {
                    let _ = IntersectClipRect(memory, card.left - s(PAD), card.top - s(PAD), card.right + s(PAD), card.top + shown);
                } else {
                    let _ = IntersectClipRect(memory, card.left - s(PAD), card.bottom - shown, card.right + s(PAD), card.bottom + s(PAD));
                }
                saved
            });
            picks = draw_icon_picker(memory, body, icons_sm, &layout, &reading, custom, &query, BUTTON_HOVER.get(), &mut tips);
            if let Some(saved) = saved {
                let _ = RestoreDC(memory, saved);
            }
            card = Some(layout.card);
            search = Some(layout.search);
        }
        PICKER_HITS.set(picks);
        PICKER_CARD.set(card);
        PICKER_SEARCH.set(search);

        // No perimeter stroke — elevation comes from CS_DROPSHADOW / DWM shadow.
        let _ = DeleteObject(title.into());
        let _ = DeleteObject(body.into());
        let _ = DeleteObject(pct_font.into());
        let _ = DeleteObject(chip_font.into());
        let _ = DeleteObject(group_font.into());
        let _ = DeleteObject(icons.into());
        let _ = DeleteObject(icons_sm.into());
        (hits, tips)
    }
}

/// The battery's width: the taskbar's battery, at the flyout's scale.
fn battery_width() -> i32 {
    gearbar::battery::size(DPI.get()).0
}

/// Right-aligned action cluster: pencil · eye · battery with equal gaps.
/// Returns `(pencil_x, eye_x, batt_x, text_right)`.
fn action_cluster_x(client_w: i32) -> (i32, i32, i32, i32) {
    let gap = s(EYE_GAP);
    let btn = s(EYE_SIZE);
    let batt_x = client_w - s(PAD) - battery_width();
    let eye_x = batt_x - gap - btn;
    let pencil_x = eye_x - gap - btn;
    let text_right = pencil_x - gap;
    (pencil_x, eye_x, batt_x, text_right)
}

fn draw_header(hdc: HDC, title: HFONT, _icons: HFONT, width: i32, hits: &mut Vec<RowHit>, tips: &mut Vec<TipHit>) {
    unsafe {
        let header_h = s(HEADER);

        // The brand icon is as big as the device icons below and fills their column; the title
        // stands in the text column.
        let brand = s(DEVICE_ICON);
        crate::app_icon::draw(hdc, s(PAD) + (s(DEVICE_ICON) - brand) / 2, (header_h - brand) / 2, brand);

        let _ = SelectObject(hdc, title.into());
        SetTextColor(hdc, COLORREF(theme().text));
        let label = wide("GearBar");
        let title_y = ui_fonts::cap_centered_y(hdc, header_h / 2);
        let _ = TextOutW(hdc, text_column(), title_y, &label);

        // Pin and close stand over the eye and battery columns of the rows below. Icon buttons are
        // all one square (the audio rows' "Don't allow" too).
        let btn = s(PILL_H);
        let (_, eye_x, batt_x, _) = action_cluster_x(width);
        let button = |center: i32| RECT {
            left: center - btn / 2,
            top: (header_h - btn) / 2,
            right: center - btn / 2 + btn,
            bottom: (header_h - btn) / 2 + btn,
        };
        let close = button(batt_x + battery_width() / 2);
        let pin = button(eye_x + s(EYE_SIZE) / 2);
        // pin-on.svg / pin-off.svg — no MDL2 rotation hacks.
        let pinned = PINNED.get();
        let pin_icon = if pinned { Icon::PinOn } else { Icon::PinOff };
        let pin_color = if pinned { crate::theme::chrome_accent() } else { COLORREF(theme().icon_muted) };
        let glyph = s(16);
        icons::draw(hdc, pin_icon, pin.left + (btn - glyph) / 2, pin.top + (btn - glyph) / 2, glyph, pin_color);
        icons::draw(hdc, Icon::Close, close.left + (btn - glyph) / 2, close.top + (btn - glyph) / 2, glyph, COLORREF(theme().icon));

        hits.push(RowHit {
            top: 0,
            bottom: header_h,
            left: pin.left,
            right: pin.right,
            action: None,
            device_key: None,
            eye: None,
            pencil: None,
            chrome: Some(ChromeHit::Pin),
            hoverable: true,
            audio: Vec::new(),
            kind_icon: None,
            fold: None,
            options: Vec::new(),
            light: None,
        });
        hits.push(RowHit {
            top: 0,
            bottom: header_h,
            left: close.left,
            right: close.right,
            action: None,
            device_key: None,
            eye: None,
            pencil: None,
            chrome: Some(ChromeHit::Close),
            hoverable: true,
            audio: Vec::new(),
            kind_icon: None,
            fold: None,
            options: Vec::new(),
            light: None,
        });
        tips.push(TipHit { rect: pin, tip: if PINNED.get() { tr("Unpin") } else { tr("Pin") } });
        tips.push(TipHit { rect: close, tip: tr("Close") });
    }
}

/// Command bar button: padding, 16 px icon, gap, label, padding, all of one size.
fn footer_button_width(label: i32) -> i32 {
    s(ICON_TEXT_GAP) + s(16) + s(ICON_TEXT_GAP) + label + s(ICON_TEXT_GAP)
}

/// Space between the flyout edge and the first and the last command button: the first icon is
/// centred in the device icon column, the last label ends at the right margin like the battery
/// column above.
fn footer_margins() -> (i32, i32) {
    (s(PAD) + (s(DEVICE_ICON) - s(16)) / 2 - s(ICON_TEXT_GAP), s(PAD) - s(ICON_TEXT_GAP))
}

fn draw_footer(hdc: HDC, body: HFONT, _icons: HFONT, y: i32, width: i32, hits: &mut Vec<RowHit>, hover: usize) {
    unsafe {
        let footer_h = s(FOOTER);
        // Command bar on its own darker layer, like the Windows 11 quick settings footer.
        fill_cell(hdc, 0, y, width, y + footer_h, theme().layer);
        fill_cell(hdc, 0, y, width, y + 1, theme().divider);
        let segments: [(Option<Action>, Icon, String, bool); 3] = [
            (Some(Action::Refresh), Icon::Refresh, tr("Refresh devices"), false),
            (Some(Action::SetupDevice), Icon::Plus, tr("Add wireless device"), false),
            (Some(Action::OpenSettings), Icon::Settings, tr("Settings"), true),
        ];
        // Content-sized buttons spread across the bar: equal space between them, the outer ones
        // aligned with the list above.
        let _ = SelectObject(hdc, body.into());
        let labels: Vec<i32> = segments.iter().map(|(_, _, label, _)| measure_text(hdc, label)).collect();
        let widths: Vec<i32> = labels.iter().map(|label| footer_button_width(*label)).collect();
        let (left_margin, right_margin) = footer_margins();
        let inner = width - left_margin - right_margin;
        let spare = (inner - widths.iter().sum::<i32>()).max(0);
        let between = spare / (segments.len() as i32 - 1);
        let mut lefts = Vec::with_capacity(segments.len());
        let mut x = left_margin;
        for w in &widths {
            lefts.push(x);
            x += w + between;
        }
        // The last button ends exactly at the margin (rounding goes into the last gap).
        if let (Some(last), Some(w)) = (lefts.last_mut(), widths.last()) {
            *last = width - right_margin - w;
        }
        let top = y + s(6);
        let bottom = y + footer_h - s(6);
        for (i, (action, icon, label, submenu)) in segments.into_iter().enumerate() {
            let button = RECT { left: lefts[i], top, right: lefts[i] + widths[i], bottom };
            // Clicks count over the whole bar: each button owns up to halfway to its neighbours.
            let hit_left = if i == 0 { 0 } else { (lefts[i - 1] + widths[i - 1] + button.left) / 2 };
            let hit_right = if i + 1 == lefts.len() { width } else { (button.right + lefts[i + 1]) / 2 };
            let row_index = hits.len();
            if hover == row_index {
                crate::fluent::fill_round(hdc, button, s(4), theme().hover);
            }
            let color = COLORREF(theme().text);
            let icon_x = button.left + s(ICON_TEXT_GAP);
            let text_x = icon_x + s(16) + s(ICON_TEXT_GAP);
            icons::draw(hdc, icon, icon_x, y + (footer_h - s(16)) / 2, s(16), color);
            let _ = SelectObject(hdc, body.into());
            SetTextColor(hdc, color);
            // Clip the label to its button so a tight monitor never paints into neighbours.
            let text = wide(&label);
            let saved = SaveDC(hdc);
            let _ = IntersectClipRect(hdc, text_x, y, button.right, y + footer_h);
            let text_y = ui_fonts::cap_centered_y(hdc, y + footer_h / 2);
            let _ = TextOutW(hdc, text_x, text_y, &text);
            let _ = RestoreDC(hdc, saved);
            if submenu {
                SETTINGS_ROW_TOP.set(y);
            }
            hits.push(RowHit {
                top: y,
                bottom: y + footer_h,
                left: hit_left,
                right: hit_right,
                action,
                device_key: None,
                eye: None,
                pencil: None,
                chrome: None,
                hoverable: true,
                audio: Vec::new(),
                kind_icon: None,
                fold: None,
                options: Vec::new(),
                light: None,
            });
        }
    }
}

/// The LOW badge at `x`, centred on the height `center` (the name's capital letters).
fn draw_low_chip(hdc: HDC, font: HFONT, x: i32, center: i32, color: [u8; 3]) -> i32 {
    unsafe {
        let label = tr("LOW");
        let text = wide(&label);
        let _ = SelectObject(hdc, font.into());
        let mut size = SIZE::default();
        let _ = GetTextExtentPoint32W(hdc, &text, &mut size);
        let (_, cap) = ui_fonts::ascent_and_cap(hdc);
        let pad_x = s(6);
        let w = size.cx + pad_x * 2;
        let h = cap + s(8);
        let y = center - h / 2;
        let rect = RECT { left: x, top: y, right: x + w, bottom: y + h };
        // WinUI InfoBadge (critical).
        crate::fluent::fill_round(hdc, rect, h / 2, crate::fluent::rgb(color));
        SetTextColor(hdc, colorref(crate::theme::on_accent_rgb()));
        let _ = TextOutW(hdc, x + pad_x, ui_fonts::cap_centered_y(hdc, y + h / 2), &text);
        w + s(6)
    }
}

/// A device row's name and status, placed by their ink (see `ui_fonts::two_lines`). Returns the
/// TextOut tops of the name and the status, and the middle of the name's capitals.
/// A section title at the left margin, its capitals centred in the header band.
/// The "Disconnected devices" header: its name and count, and a chevron at the right margin
/// (down while open).
fn draw_fold_header(hdc: HDC, font: HFONT, top: i32, client_w: i32, title: &str, count: usize, open: bool) {
    draw_group_header(hdc, font, top, &format!("{title} ({count})"));
    let glyph = s(EYE_SIZE);
    let chevron = if open { Icon::ChevronDown } else { Icon::ChevronRight };
    icons::draw(hdc, chevron, client_w - s(PAD) - glyph, top + (s(GROUP_H) - glyph) / 2, glyph, COLORREF(theme().icon));
}

fn draw_group_header(hdc: HDC, font: HFONT, top: i32, title: &str) {
    unsafe {
        let _ = SelectObject(hdc, font.into());
        SetTextColor(hdc, COLORREF(theme().text_secondary));
        let text = wide(title);
        let _ = TextOutW(hdc, s(PAD), ui_fonts::cap_centered_y(hdc, top + s(GROUP_H) / 2), &text);
    }
}

fn row_text(hdc: HDC, title: HFONT, body: HFONT, row_top: i32) -> (i32, i32, i32) {
    ui_fonts::two_lines(hdc, title, body, row_top + s(ROW) / 2, s(ROW_PITCH))
}

fn draw_device(
    hdc: HDC,
    title: HFONT,
    body: HFONT,
    _pct_font: HFONT,
    chip_font: HFONT,
    _icons: HFONT,
    _icons_sm: HFONT,
    y: i32,
    client_w: i32,
    reading: &DeviceStatus,
    strip_visible: bool,
    editing: bool,
    low: bool,
    // Some(unfolded) when the device has options: their chevron goes before the pencil.
    fold: Option<bool>,
) -> (Option<RECT>, Option<RECT>, Option<(RECT, String)>, Option<RECT>) {
    unsafe {
        let row_h = s(ROW);
        let (name_y, status_y, name_mid) = row_text(hdc, title, body, y);
        let icon_h = s(DEVICE_ICON);
        let icon_top = y + (row_h - icon_h) / 2;

        let btn = s(EYE_SIZE);
        // [icon] | name…  pencil · eye · battery (right-aligned, equal gaps)
        let (pencil_x, eye_x, batt_x, text_right) = action_cluster_x(client_w);
        let fold_x = pencil_x - s(EYE_GAP) - btn;
        let text_right = if fold.is_some() { fold_x - s(EYE_GAP) } else { text_right };
        let text_left = text_column();
        let text_max = (text_right - text_left).max(s(24));

        let icon_color = if low {
            colorref(low_rgb(reading))
        } else if reading.asleep || !reading.connected {
            COLORREF(theme().icon_muted)
        } else {
            COLORREF(theme().icon)
        };
        icons::draw_device(hdc, reading.icon(), s(PAD), icon_top, icon_h, icon_color);

        // Asleep or disconnected: the whole row fades, so it reads as off at a glance.
        let off = reading.asleep || !reading.connected;
        if !editing {
            let _ = SelectObject(hdc, title.into());
            SetTextColor(hdc, COLORREF(if off { theme().text_muted } else { theme().text }));
            let name_budget = text_max;
            let fitted = fit_name(hdc, &reading.name, if low { (name_budget - s(40)).max(s(24)) } else { name_budget });
            let name = wide(&fitted);
            let mut name_size = SIZE::default();
            let _ = GetTextExtentPoint32W(hdc, &name, &mut name_size);
            let _ = TextOutW(hdc, text_left, name_y, &name);
            if low {
                let _ = draw_low_chip(hdc, chip_font, text_left + name_size.cx + s(8), name_mid, low_rgb(reading));
            }
        }

        let detail = status_line(reading, low);
        let _ = SelectObject(hdc, body.into());
        SetTextColor(
            hdc,
            if low {
                colorref(low_rgb(reading))
            } else if off {
                COLORREF(theme().text_muted)
            } else {
                COLORREF(theme().text_secondary)
            },
        );
        let detail_w = wide(&fit_name(hdc, &detail, text_max));
        let _ = TextOutW(hdc, text_left, status_y, &detail_w);

        let btn_y = y + (row_h - btn) / 2;
        let hit_pad = s(4);
        let pencil_rect =
            RECT { left: pencil_x - hit_pad, top: btn_y - hit_pad, right: pencil_x + btn + hit_pad, bottom: btn_y + btn + hit_pad };
        let eye_rect = RECT { left: eye_x - hit_pad, top: btn_y - hit_pad, right: eye_x + btn + hit_pad, bottom: btn_y + btn + hit_pad };
        if editing {
            icons::draw(hdc, Icon::Check, pencil_x, btn_y, btn, crate::theme::chrome_accent());
            icons::draw(hdc, Icon::Close, eye_x, btn_y, btn, colorref(critical()));
        } else {
            icons::draw(hdc, Icon::Pen, pencil_x, btn_y, btn, COLORREF(theme().icon));
            let eye = if strip_visible { Icon::Eye } else { Icon::EyeOff };
            let eye_color = if strip_visible { COLORREF(theme().icon) } else { COLORREF(theme().icon_muted) };
            icons::draw(hdc, eye, eye_x, btn_y, btn, eye_color);
        }

        // The taskbar's battery, right-aligned with the action cluster (exact % on tooltip): the
        // outline in the icon colour, the charge in the level's, green while charging.
        let live = reading.connected && !reading.asleep;
        let outline = COLORREF(if live { theme().icon } else { theme().icon_muted });
        let charge =
            if live && reading.charging { colorref(crate::theme::bolt_rgb(theme().light)) } else { colorref(percent_color(reading)) };
        gearbar::battery::draw(
            hdc,
            reading.percent,
            reading.charging,
            strip::battery_shows_level(),
            batt_x,
            y + row_h / 2,
            DPI.get(),
            outline,
            charge,
        );
        let tip_label = if reading.percent >= 0 {
            format!("{}%", reading.percent)
        } else if !reading.level_text.is_empty() {
            reading.level_text.clone()
        } else {
            "–".into()
        };
        let batt_rect = RECT { left: batt_x - s(2), top: y, right: client_w - s(PAD) + s(2), bottom: y + row_h };

        // The options' chevron, like the "Disconnected devices" header's: right when folded,
        // down when unfolded. The rename box takes its place.
        let fold_rect = fold.filter(|_| !editing).map(|open| {
            let chevron = if open { Icon::ChevronDown } else { Icon::ChevronRight };
            icons::draw(hdc, chevron, fold_x, btn_y, btn, COLORREF(theme().icon));
            RECT { left: fold_x - hit_pad, top: btn_y - hit_pad, right: fold_x + btn + hit_pad, bottom: btn_y + btn + hit_pad }
        });

        (Some(eye_rect), Some(pencil_rect), Some((batt_rect, tip_label)), fold_rect)
    }
}

/// The mouse's options from `top`: Windows' pointer speed as a slider and "Enhance pointer
/// precision" as a check box, each on a line as tall as the sound buttons' and centred like them.
/// The Bluetooth line: "Turn off" (a game controller switches itself off without its link) or
/// "Disconnect" (the rest), and "Remove" (unpair). Two equal buttons over the row's width, like
/// the sound buttons.
#[allow(clippy::too_many_arguments)]
fn draw_bluetooth_row(
    hdc: HDC,
    font: HFONT,
    top: i32,
    client_w: i32,
    reading: &DeviceStatus,
    hover: Option<RECT>,
    surface: u32,
    tips: &mut Vec<TipHit>,
) -> [OptionHit; 2] {
    let (button, button_hover, stroke) =
        (on_surface(theme().button, surface), on_surface(theme().card_hover, surface), on_surface(theme().divider, surface));
    let gamepad = reading.kind == gearbar::device::DeviceKind::Gamepad;
    let (off_label, off_tip) = if gamepad {
        (tr("Turn off"), tr("Turns the controller off: it is disconnected from Bluetooth"))
    } else {
        (tr("Disconnect"), tr("Disconnects it from Bluetooth. It stays paired and connects again from the device"))
    };
    unsafe {
        let _ = SelectObject(hdc, font.into());
        let pill_top = top + s(AUDIO_ROW) - s(PILL_H) - s(PAD);
        let center = pill_top + s(PILL_H) / 2;
        let width = (client_w - 2 * s(PAD) - s(PILL_GAP)) / 2;
        let off = RECT { left: s(PAD), top: pill_top, right: s(PAD) + width, bottom: pill_top + s(PILL_H) };
        let remove = RECT { left: off.right + s(PILL_GAP), right: client_w - s(PAD), ..off };
        for (rect, icon, label, tip) in [
            (off, Icon::Power, off_label, off_tip),
            (remove, Icon::Delete, tr("Remove"), tr("Removes it from Windows: to use it again, pair it anew")),
        ] {
            crate::fluent::outline_round(hdc, rect, s(4), if hover == Some(rect) { button_hover } else { button }, stroke);
            let label = fit_name(hdc, &label, rect.right - rect.left - pill_width(0));
            let content = s(EYE_SIZE) + s(ICON_TEXT_GAP) + measure_text(hdc, &label);
            let icon_x = rect.left + (rect.right - rect.left - content) / 2;
            icons::draw(hdc, icon, icon_x, center - s(EYE_SIZE) / 2, s(EYE_SIZE), COLORREF(theme().icon));
            SetTextColor(hdc, COLORREF(theme().text));
            let text = wide(&label);
            let _ = TextOutW(hdc, icon_x + s(EYE_SIZE) + s(ICON_TEXT_GAP), ui_fonts::cap_centered_y(hdc, center), &text);
            tips.push(TipHit { rect, tip });
        }
        [OptionHit::Disconnect(off), OptionHit::Remove(remove)]
    }
}

/// Unpairs `key` from Windows after asking, then has the list read again.
fn remove_device(key: &str) {
    let found = VIEW.with(|v| {
        v.borrow()
            .as_ref()
            .and_then(|view| view.readings.iter().find(|r| r.key == key).and_then(|r| r.bt_address.map(|a| (a, r.name.clone()))))
    });
    let Some((address, name)) = found else { return };
    let Some(tx) = ACTION_TX.take() else { return };
    ACTION_TX.set(Some(tx.clone()));
    if !show_confirm_dialog(&trf(
        "Remove {name} from Windows?\n\nIt is unpaired: to use it again, pair it anew in Bluetooth settings.",
        &[("name", &name)],
    )) {
        return;
    }
    std::thread::spawn(move || {
        if gearbar::bt_link::remove(address) {
            std::thread::sleep(Duration::from_millis(1500));
        }
        let _ = tx.send(Action::Refresh);
    });
}

/// Ends `key`'s Bluetooth link in the background, then has the list read again (the device moves
/// to "Disconnected devices").
fn disconnect_device(key: &str) {
    let address =
        VIEW.with(|v| v.borrow().as_ref().and_then(|view| view.readings.iter().find(|r| r.key == key).and_then(|r| r.bt_address)));
    let Some(address) = address else { return };
    let Some(tx) = ACTION_TX.take() else { return };
    ACTION_TX.set(Some(tx.clone()));
    std::thread::spawn(move || {
        if gearbar::bt_link::disconnect(address) {
            // Windows reports the device gone a moment after the link ends.
            std::thread::sleep(Duration::from_millis(1500));
        }
        let _ = tx.send(Action::Refresh);
    });
}

/// The ends of a slider's track between `start` and `right` (its thumb stays inside them).
fn slider_track(start: i32, right: i32) -> (i32, i32) {
    let thumb = s(20);
    (start + thumb / 2, right - thumb / 2)
}

/// The WinUI slider: a track with its part up to `x` in the accent colour and a thumb there.
/// Returns its hit area.
fn draw_slider(hdc: HDC, (left, right): (i32, i32), c: i32, x: i32, hover: Option<RECT>, dragged: bool, surface: u32) -> RECT {
    let accent = crate::theme::chrome_accent().0;
    let track_h = s(4);
    let track = |l: i32, r: i32| RECT { left: l, top: c - track_h / 2, right: r, bottom: c - track_h / 2 + track_h };
    crate::fluent::fill_round(hdc, track(left - track_h / 2, right + track_h / 2), track_h / 2, on_surface(theme().divider, surface));
    crate::fluent::fill_round(hdc, track(left - track_h / 2, x), track_h / 2, accent);
    draw_thumb(hdc, (left, right), c, x, accent, hover, dragged, surface)
}

/// A slider's thumb at `x`: a ring in the control colour around a dot in `color` that grows under
/// the pointer and while dragged. Returns the slider's hit area.
fn draw_thumb(hdc: HDC, (left, right): (i32, i32), c: i32, x: i32, color: u32, hover: Option<RECT>, dragged: bool, surface: u32) -> RECT {
    let palette = theme();
    let thumb = s(20);
    let rect =
        RECT { left: left - thumb / 2, top: c - thumb / 2 - s(PAIR_GAP), right: right + thumb / 2, bottom: c + thumb / 2 + s(PAIR_GAP) };
    let knob = RECT { left: x - thumb / 2, top: c - thumb / 2, right: x - thumb / 2 + thumb, bottom: c - thumb / 2 + thumb };
    crate::fluent::outline_round(hdc, knob, thumb / 2, on_surface(palette.card_hover, surface), on_surface(palette.divider, surface));
    let dot = if hover == Some(rect) || dragged { s(14) } else { s(12) };
    let dot_rect = RECT { left: x - dot / 2, top: c - dot / 2, right: x - dot / 2 + dot, bottom: c - dot / 2 + dot };
    crate::fluent::fill_round(hdc, dot_rect, dot / 2, color);
    rect
}

/// The colour wheel as a slider's track. Between two of its six pure colours only one channel
/// changes, so six gradients draw it exactly.
fn draw_hue_track(hdc: HDC, (left, right): (i32, i32), c: i32) {
    let half = s(8) / 2;
    // Red at both ends, rounded like the other sliders' tracks.
    let ends = RECT { left: left - half, top: c - half, right: right + half, bottom: c + half };
    crate::fluent::fill_round(hdc, ends, half, lighting::hue_color(0));
    let corner = |step: i32, y: i32| {
        let [r, g, b] = [0, 8, 16].map(|shift| ((lighting::hue_color(step as u16 * 60) >> shift & 0xFF) as u16) << 8);
        TRIVERTEX { x: left + (right - left) * step / 6, y, Red: r, Green: g, Blue: b, Alpha: 0 }
    };
    for step in 0..6 {
        let corners = [corner(step, c - half), corner(step + 1, c + half)];
        let mesh = GRADIENT_RECT { UpperLeft: 0, LowerRight: 1 };
        unsafe {
            let _ = GradientFill(hdc, &corners, &raw const mesh as *const _, 1, GRADIENT_FILL_RECT_H);
        }
    }
}

/// Three colours that run into each other.
fn draw_preview(hdc: HDC, rect: RECT, colours: [u32; 3]) {
    let corner = |x: i32, y: i32, colour: u32| {
        let [r, g, b] = [0, 8, 16].map(|shift| ((colour >> shift & 0xFF) as u16) << 8);
        TRIVERTEX { x, y, Red: r, Green: g, Blue: b, Alpha: 0 }
    };
    let middle = (rect.left + rect.right) / 2;
    let corners = [
        corner(rect.left, rect.top, colours[0]),
        corner(middle, rect.bottom, colours[1]),
        corner(middle, rect.top, colours[1]),
        corner(rect.right, rect.bottom, colours[2]),
    ];
    let halves = [GRADIENT_RECT { UpperLeft: 0, LowerRight: 1 }, GRADIENT_RECT { UpperLeft: 2, LowerRight: 3 }];
    unsafe {
        let _ = GradientFill(hdc, &corners, halves.as_ptr().cast(), 2, GRADIENT_FILL_RECT_H);
    }
}

/// The "Lighting" section from `y`: its header, then a row per light. Returns where it ends.
fn draw_lights(
    hdc: HDC,
    title: HFONT,
    body: HFONT,
    group_font: HFONT,
    mut y: i32,
    client_w: i32,
    hover: usize,
    hits: &mut Vec<RowHit>,
    tips: &mut Vec<TipHit>,
) -> i32 {
    let lights = light_rows();
    if lights.is_empty() {
        return y;
    }
    // A button over the whole width, like "Disconnected devices".
    if hover == hits.len() {
        fill_hover(hdc, y, s(GROUP_H), client_w);
    }
    let count = LIGHTS.with(|l| l.borrow().len());
    draw_fold_header(hdc, group_font, y, client_w, &tr("Lighting"), count, LIGHTS_OPEN.get());
    hits.push(RowHit { top: y, bottom: y + s(GROUP_H), chrome: Some(ChromeHit::FoldLights), hoverable: true, ..Default::default() });
    y += s(GROUP_H);
    let end = y + lights_shown(lights.iter().map(light_row_height).sum());
    if end == y {
        return end;
    }
    let (first_hit, first_tip) = (hits.len(), tips.len());
    let folding = unsafe { SaveDC(hdc) };
    unsafe {
        let _ = IntersectClipRect(hdc, 0, 0, client_w, end);
    }
    for light in &lights {
        let row_h = light_row_height(light);
        let hovered = hover == hits.len();
        if hovered {
            fill_hover(hdc, y, row_h, client_w);
        }
        let surface = if hovered { theme().hover } else { theme().bg };
        let button = BUTTON_HOVER.get();
        let mut options = Vec::new();
        if row_h > s(ROW) {
            unsafe {
                let saved = SaveDC(hdc);
                let _ = IntersectClipRect(hdc, 0, y, client_w, y + row_h);
                let first_tip = tips.len();
                options = draw_light_options(hdc, body, y + s(ROW), client_w, light, button, surface, tips);
                let _ = RestoreDC(hdc, saved);
                options.retain(|hit| hit.rect().bottom <= y + row_h);
                let mut index = 0;
                tips.retain(|tip| {
                    index += 1;
                    index <= first_tip || tip.rect.bottom <= y + row_h
                });
            }
        }
        let (power, fold) = draw_light(hdc, title, body, y, client_w, light, button);
        tips.push(TipHit { rect: power, tip: if light.look.on { tr("Turn off") } else { tr("Turn on") } });
        tips.push(TipHit { rect: fold, tip: if expanded(&light.key) { tr("Hide options") } else { tr("Show options") } });
        options.push(OptionHit::LightPower(power));
        hits.push(RowHit {
            top: y,
            bottom: y + row_h,
            hoverable: true,
            fold: Some(fold),
            options,
            light: Some(light.key.clone()),
            ..Default::default()
        });
        y += row_h;
    }
    unsafe {
        let _ = RestoreDC(hdc, folding);
    }
    // While the section folds, only what shows can be hit.
    let mut index = 0;
    hits.retain(|hit| {
        index += 1;
        index <= first_hit || hit.bottom <= end
    });
    let mut index = 0;
    tips.retain(|tip| {
        index += 1;
        index <= first_tip || tip.rect.bottom <= end
    });
    end
}

fn effect_label(effect: Effect) -> String {
    match effect {
        Effect::Solid => tr("Solid"),
        Effect::Breathing => tr("Breathing"),
        Effect::Rainbow => tr("Rainbow"),
        Effect::Device => tr("Device default"),
        Effect::Wave => tr("Wave"),
        Effect::Aurora => tr("Aurora"),
        Effect::Campfire => tr("Campfire"),
        Effect::Ocean => tr("Ocean"),
        Effect::Storm => tr("Thunderstorm"),
        Effect::Fireflies => tr("Fireflies"),
        Effect::Comet => tr("Comet"),
        Effect::Heartbeat => tr("Heartbeat"),
        Effect::Sky => tr("Sky"),
        Effect::Battery => tr("Charge level"),
    }
}

/// What an effect does, where its name does not say it.
fn effect_tip(effect: Effect) -> Option<String> {
    match effect {
        Effect::Comet => Some(tr("Flies from light to light")),
        Effect::Sky => Some(tr("Follows the time of day")),
        Effect::Battery => Some(tr("Shows the lowest battery")),
        _ => None,
    }
}

/// What a light does, in words.
fn light_status(light: &Light) -> String {
    let look = light.look;
    match (light.note, look.on, look.effect) {
        (Note::Asleep, ..) => tr("Asleep"),
        (Note::Overridden, true, _) => tr("Another program changed it"),
        (_, false, _) => tr("Off"),
        // The lights differ, or show their own lighting.
        (_, true, Effect::Device) if light.kind == Kind::All => format!("{}%", look.brightness),
        (_, true, Effect::Device) => effect_label(Effect::Device),
        (_, true, effect) => format!("{} · {}%", effect_label(effect), look.brightness),
    }
}

/// A light's row: icon, name, what it does, the chevron of its options and its switch. Returns
/// the hit areas of the switch and the chevron.
fn draw_light(hdc: HDC, title: HFONT, body: HFONT, y: i32, client_w: i32, light: &Light, hover: Option<RECT>) -> (RECT, RECT) {
    let (name_y, status_y, _) = row_text(hdc, title, body, y);
    let on = light.look.on;
    let mid = y + s(ROW) / 2;
    let pad = s(4);
    let right = client_w - s(PAD);
    let power = RECT { left: right - s(40) - pad, top: mid - s(10) - pad, right: right + pad, bottom: mid + s(10) + pad };
    let glyph = s(EYE_SIZE);
    let fold_x = right - s(40) - s(EYE_GAP) - glyph;
    let fold = RECT { left: fold_x - pad, top: mid - glyph / 2 - pad, right: fold_x + glyph + pad, bottom: mid - glyph / 2 + glyph + pad };
    let max = (fold_x - s(EYE_GAP) - text_column()).max(s(24));
    let palette = theme();
    let icon = match light.kind {
        Kind::All => Icon::Light,
        Kind::Device(kind) => kind.icon(),
        Kind::Case => Icon::Board,
    };
    icons::draw_device(
        hdc,
        icon,
        s(PAD),
        y + (s(ROW) - s(DEVICE_ICON)) / 2,
        s(DEVICE_ICON),
        COLORREF(if on { palette.icon } else { palette.icon_muted }),
    );
    unsafe {
        let _ = SelectObject(hdc, title.into());
        SetTextColor(hdc, COLORREF(if on { palette.text } else { palette.text_muted }));
        let name = fit_name(hdc, &light.name, max);
        let _ = TextOutW(hdc, text_column(), name_y, &wide(&name));
        let _ = SelectObject(hdc, body.into());
        SetTextColor(hdc, COLORREF(if on { palette.text_secondary } else { palette.text_muted }));
        let status = fit_name(hdc, &light_status(light), max);
        let _ = TextOutW(hdc, text_column(), status_y, &wide(&status));
    }
    let chevron = if expanded(&light.key) { Icon::ChevronDown } else { Icon::ChevronRight };
    icons::draw(hdc, chevron, fold_x, mid - glyph / 2, glyph, COLORREF(palette.icon));
    crate::fluent::draw_toggle(hdc, right, mid, on, hover == Some(power), s);
    (power, fold)
}

/// A light's options from `top`: brightness, ready colours, any colour, effects.
fn draw_light_options(
    hdc: HDC,
    font: HFONT,
    top: i32,
    client_w: i32,
    light: &Light,
    hover: Option<RECT>,
    surface: u32,
    tips: &mut Vec<TipHit>,
) -> Vec<OptionHit> {
    let palette = theme();
    let accent = crate::theme::chrome_accent().0;
    let (left, right) = (s(PAD), client_w - s(PAD));
    let center = |line: i32| top + line * s(AUDIO_ROW) + s(AUDIO_ROW) - s(PAD) - s(PILL_H) / 2;
    let look = light.look;
    // The colour shown now, if the light shows one.
    let color = look.effect.has_color().then_some(look.color);
    let drag = SLIDER_DRAG.with(|d| d.borrow().clone());
    let mut hits = Vec::new();
    unsafe {
        let _ = SelectObject(hdc, font.into());
        SetTextColor(hdc, COLORREF(palette.text));
        let (brightness, colour) = (tr("Brightness"), tr("Colour"));
        // Both sliders start in one column, after the longer label.
        let start = left + measure_text(hdc, &brightness).max(measure_text(hdc, &colour)) + s(PAD);
        let (l, r) = slider_track(start, right);

        let c = center(0);
        let _ = TextOutW(hdc, left, ui_fonts::cap_centered_y(hdc, c), &wide(&brightness));
        let level = i32::from(look.brightness);
        let dragged = matches!(&drag, Some(SliderDrag::Brightness(key, ..)) if *key == light.key);
        let rect = draw_slider(hdc, (l, r), c, l + (r - l) * level / 100, hover, dragged, surface);
        tips.push(TipHit { rect, tip: format!("{level}%") });
        hits.push(OptionHit::Brightness { rect, left: l, right: r });

        let c = center(1);
        let _ = TextOutW(hdc, left, ui_fonts::cap_centered_y(hdc, c), &wide(&colour));
        draw_hue_track(hdc, (l, r), c);
        // White has no place on the wheel: its thumb waits at the start.
        let hue = i32::from(lighting::color_hue(look.color).unwrap_or(0));
        let dragged = matches!(&drag, Some(SliderDrag::Hue(key, ..)) if *key == light.key);
        let rect = draw_thumb(hdc, (l, r), c, l + (r - l) * hue / 359, look.color, hover, dragged, surface);
        hits.push(OptionHit::Hue { rect, left: l, right: r });

        // The ready colours: small round buttons under the colour slider's track.
        let c = center(2) - s(4);
        let cell = s(SWATCH);
        let last = SWATCHES.len() as i32 - 1;
        for (i, &swatch) in SWATCHES.iter().enumerate() {
            let x = l - cell / 2 + i as i32 * (r - l) / last;
            let rect = RECT { left: x, top: c - cell / 2, right: x + cell, bottom: c - cell / 2 + cell };
            let selected = color == Some(swatch);
            let ring = if selected || hover == Some(rect) { palette.text } else { on_surface(palette.divider, surface) };
            crate::fluent::outline_round(hdc, rect, cell / 2, if selected { surface } else { swatch }, ring);
            if selected {
                let inset = s(3);
                let dot = RECT { left: rect.left + inset, top: rect.top + inset, right: rect.right - inset, bottom: rect.bottom - inset };
                crate::fluent::outline_round(hdc, dot, cell / 2 - inset, swatch, on_surface(palette.divider, surface));
            }
            hits.push(OptionHit::Swatch { rect, color: swatch });
        }

        // Effects: equal buttons, the current one tonal accent like the icon picker's.
        let base = on_surface(palette.button, surface);
        let effects_top = top + 3 * s(AUDIO_ROW);
        let (buttons, heading, _) = effect_buttons(light, right - left);
        if let Some(y) = heading {
            let c = effects_top + y + s(SCENES_H) / 2;
            SetTextColor(hdc, COLORREF(palette.text_secondary));
            let _ = TextOutW(hdc, left, ui_fonts::cap_centered_y(hdc, c), &wide(&tr("Scenes")));
            let rect = RECT { left, top: c - s(SCENES_H) / 2, right, bottom: c + s(SCENES_H) / 2 };
            tips.push(TipHit { rect, tip: tr("GearBar draws these while it is running") });
        }
        for (effect, place) in buttons {
            let rect = RECT {
                left: left + place.left,
                top: effects_top + place.top,
                right: left + place.right,
                bottom: effects_top + place.bottom,
            };
            let (x, width, c) = (rect.left, rect.right - rect.left, (rect.top + rect.bottom) / 2);
            let (hovered, selected) = (hover == Some(rect), look.effect == effect);
            let fill = match (selected, hovered) {
                (true, _) => blend(base, accent, if hovered { 0.30 } else { 0.20 }),
                (false, true) => on_surface(palette.card_hover, surface),
                (false, false) => base,
            };
            let stroke = if selected { blend(base, accent, 0.35) } else { on_surface(palette.divider, surface) };
            crate::fluent::outline_round(hdc, rect, s(4), fill, stroke);
            let label = fit_name(hdc, &effect_label(effect), width - 2 * s(ICON_TEXT_GAP));
            SetTextColor(hdc, COLORREF(if selected { accent } else { palette.text }));
            // A scene's colours run along the foot of its button.
            let lift = if effect.is_scene() { s(2) } else { 0 };
            let _ = TextOutW(hdc, x + (width - measure_text(hdc, &label)) / 2, ui_fonts::cap_centered_y(hdc, c) - lift, &wide(&label));
            if let Some(colours) = effect.preview() {
                draw_preview(
                    hdc,
                    RECT { left: x + s(8), top: rect.bottom - s(5), right: rect.right - s(8), bottom: rect.bottom - s(3) },
                    colours,
                );
            }
            if let Some(tip) = effect_tip(effect) {
                tips.push(TipHit { rect, tip });
            }
            hits.push(OptionHit::Effect { rect, effect });
        }
    }
    hits
}

/// The light option at `point`, with its light.
fn light_hit_at(point: POINT) -> Option<(String, OptionHit)> {
    let row = hit_row(point)?;
    let key = row.light?;
    row.options.into_iter().find(|hit| point_in_rect(point, hit.rect())).map(|hit| (key, hit))
}

/// The light whose name line is at `point`: a click there folds and unfolds its options.
fn light_header_at(point: POINT) -> Option<String> {
    let row = hit_row(point)?;
    let fold = row.fold?;
    row.light.filter(|_| point.y < (fold.top + fold.bottom + s(ROW)) / 2)
}

/// Shows the lights found; also called while the flyout is closed, for its next opening.
pub fn set_lights(lights: &[Light]) {
    // What the user is choosing right now is newer.
    let choosing = SLIDER_DRAG.with(|d| matches!(*d.borrow(), Some(SliderDrag::Brightness(..) | SliderDrag::Hue(..))));
    if choosing || LIGHTS.with(|l| *l.borrow() == lights) {
        return;
    }
    let before = lights_height();
    LIGHTS.with(|l| *l.borrow_mut() = lights.to_vec());
    let window = WINDOW.get();
    if window.is_invalid() {
        return;
    }
    if lights_height() == before {
        unsafe {
            let _ = InvalidateRect(Some(window), None, false);
        }
    } else {
        // The rows below move: neither a rename field nor a dragged row would follow.
        cancel_edit();
        // Its opening glide would put the window back at its old place.
        crate::anim::finish(window);
        fit_to_content(window);
    }
}

/// Changes a light, or all, and has the new looks shown.
fn edit_light(window: HWND, key: &str, edit: Edit, settled: bool) {
    let changed = LIGHTS.with(|l| {
        let mut lights = l.borrow_mut();
        let changed = lighting::edit(&mut lights, key, edit);
        // The end of a drag counts even when its last step changed nothing.
        let slid = settled && matches!(edit, Edit::Brightness(_) | Edit::Color(_));
        let ends = |light: &&Light| slid && (key == lighting::ALL || light.key == key);
        lights.iter().filter(ends).map(|light| (light.key.clone(), light.look)).chain(changed).collect::<Looks>()
    });
    if changed.is_empty() {
        return;
    }
    emit(Action::SetLights { looks: changed, settled });
    // A null window would repaint the whole desktop (tests have none).
    if !window.is_invalid() {
        unsafe {
            let _ = InvalidateRect(Some(window), None, false);
        }
    }
}

fn click_light(window: HWND, key: &str, hit: OptionHit) {
    let edit = match hit {
        OptionHit::LightPower(_) => {
            let on = light_rows().iter().any(|light| light.key == key && light.look.on);
            Edit::Power(!on)
        }
        OptionHit::Swatch { color, .. } => Edit::Color(color),
        OptionHit::Effect { effect, .. } => Edit::Effect(effect),
        _ => return,
    };
    edit_light(window, key, edit, true);
}

/// Moves the slider being dragged to `x`; `save` on release.
fn slide(window: HWND, x: i32, drag: &SliderDrag, save: bool) {
    let at = |left: i32, right: i32, max: i32| ((x - left).clamp(0, right - left) * max + (right - left) / 2) / (right - left).max(1);
    match drag {
        SliderDrag::Speed(left, right) => slide_speed(window, x, (*left, *right), save),
        SliderDrag::Brightness(key, left, right) => edit_light(window, key, Edit::Brightness(at(*left, *right, 100) as u8), save),
        SliderDrag::Hue(key, left, right) => {
            edit_light(window, key, Edit::Color(lighting::hue_color(at(*left, *right, 359) as u16)), save);
        }
    }
}

/// Ends a drag without a release (the flyout closes under it, or missed it): the last value stays.
fn finish_slide() {
    let key = match SLIDER_DRAG.take() {
        Some(SliderDrag::Brightness(key, ..) | SliderDrag::Hue(key, ..)) => key,
        Some(SliderDrag::Speed(..)) => {
            gearbar::pointer::set_speed(POINTER.get().speed, true);
            return;
        }
        None => return,
    };
    let looks: Looks = LIGHTS.with(|l| {
        l.borrow().iter().filter(|light| key == lighting::ALL || light.key == key).map(|light| (light.key.clone(), light.look)).collect()
    });
    emit(Action::SetLights { looks, settled: true });
}

fn draw_mouse_options(
    hdc: HDC,
    font: HFONT,
    top: i32,
    client_w: i32,
    hover: Option<RECT>,
    surface: u32,
    tips: &mut Vec<TipHit>,
) -> Vec<OptionHit> {
    let pointer = POINTER.get();
    let palette = theme();
    let accent = crate::theme::chrome_accent().0;
    let mut hits = Vec::new();
    unsafe {
        let _ = SelectObject(hdc, font.into());
        let center = |line: i32| top + line * s(AUDIO_ROW) + s(AUDIO_ROW) - s(PAD) - s(PILL_H) / 2;
        let left = s(PAD);
        let right = client_w - s(PAD);
        let system = tr("Windows setting for every mouse");

        // Pointer speed: label, then the slider to the right margin.
        let c = center(0);
        let label = tr("Pointer speed");
        SetTextColor(hdc, COLORREF(palette.text));
        let _ = TextOutW(hdc, left, ui_fonts::cap_centered_y(hdc, c), &wide(&label));
        let start = left + measure_text(hdc, &label) + s(PAD);
        let (track_left, track_right) = slider_track(start, right);
        let x = gearbar::pointer::speed_x(pointer.speed, track_left, track_right);
        let dragged = SLIDER_DRAG.with(|d| matches!(*d.borrow(), Some(SliderDrag::Speed(..))));
        let rect = draw_slider(hdc, (track_left, track_right), c, x, hover, dragged, surface);
        tips.push(TipHit { rect, tip: format!("{} · {}", trf("Speed {value} of 20", &[("value", &pointer.speed.to_string())]), system) });
        hits.push(OptionHit::Speed { rect, left: track_left, right: track_right });

        // Enhance pointer precision: the WinUI check box, then its label.
        let c = center(1);
        let label = tr("Enhance pointer precision");
        let box_size = s(20);
        let check = RECT { left, top: c - box_size / 2, right: left + box_size, bottom: c - box_size / 2 + box_size };
        let rect = RECT {
            left: left - s(PAIR_GAP),
            top: c - s(PILL_H) / 2,
            right: left + box_size + s(8) + measure_text(hdc, &label) + s(PAIR_GAP),
            bottom: c + s(PILL_H) / 2,
        };
        let hovered = hover == Some(rect);
        if pointer.precision {
            let fill = if hovered { blend(accent, surface, 0.1) } else { accent };
            crate::fluent::fill_round(hdc, check, s(4), fill);
            let on_accent = if palette.light { 0x00FF_FFFF } else { 0x0000_0000 };
            let glyph = s(14);
            icons::draw(hdc, Icon::Check, check.left + (box_size - glyph) / 2, c - glyph / 2, glyph, COLORREF(on_accent));
        } else {
            let fill = if hovered { on_surface(palette.card_hover, surface) } else { on_surface(palette.button, surface) };
            crate::fluent::outline_round(hdc, check, s(4), fill, on_surface(palette.text_secondary, surface));
        }
        SetTextColor(hdc, COLORREF(palette.text));
        let _ = TextOutW(hdc, check.right + s(8), ui_fonts::cap_centered_y(hdc, c), &wide(&label));
        tips.push(TipHit { rect, tip: system });
        hits.push(OptionHit::Precision(rect));
    }
    hits
}

/// The mouse setting at `point`.
fn option_hit_at(point: POINT) -> Option<OptionHit> {
    hit_row(point)?.options.into_iter().find(|hit| point_in_rect(point, hit.rect()))
}

/// The options chevron at `point`, with its device.
fn fold_hit_at(point: POINT) -> Option<String> {
    let row = hit_row(point)?;
    row.fold.filter(|rect| point_in_rect(point, *rect)).and(row.device_key.or(row.light))
}

/// The sections' fold animations' ids among `anim`'s.
const OFFLINE_ANIM_ID: HWND = HWND(0xF01E as *mut core::ffi::c_void);
const LIGHTS_ANIM_ID: HWND = HWND(0xF01F as *mut core::ffi::c_void);

type Local<T> = &'static std::thread::LocalKey<Cell<T>>;

/// Folds or unfolds "Disconnected devices".
fn toggle_offline(window: HWND) {
    emit(Action::SetOfflineOpen(toggle_section(window, &OFFLINE_OPEN, &OFFLINE_ANIM, OFFLINE_ANIM_ID)));
}

/// Folds or unfolds "Lighting".
fn toggle_lights(window: HWND) {
    emit(Action::SetLightsOpen(toggle_section(window, &LIGHTS_OPEN, &LIGHTS_ANIM, LIGHTS_ANIM_ID)));
}

/// Folds or unfolds a section like a device's options (`toggle_options`); returns which.
fn toggle_section(window: HWND, is_open_now: Local<bool>, anim: Local<Option<f32>>, id: HWND) -> bool {
    let from = anim.get().unwrap_or(if is_open_now.get() { 1.0 } else { 0.0 });
    let open = !is_open_now.get();
    crate::anim::cancel(id);
    is_open_now.set(open);
    anim.set(Some(from));
    HOVER.set(usize::MAX);
    crate::anim::run_keyed(
        id,
        if open { crate::anim::OPEN_MS } else { crate::anim::CLOSE_MS },
        move |t| {
            let part = if open { from + (1.0 - from) * crate::anim::decelerate(t) } else { from * (1.0 - crate::anim::accelerate(t)) };
            anim.set(Some(part));
            if is_open() {
                fit_to_content(window);
            }
        },
        move || {
            anim.set(None);
            if is_open() {
                fit_to_content(window);
            }
        },
    );
    open
}

/// The options' fold animation's id among `anim`'s (not the flyout's handle, so it never cuts
/// the flyout's own fade short).
const FOLD_ANIM_ID: HWND = HWND(0xF01D as *mut core::ffi::c_void);

/// Folds or unfolds a device's options and keeps the choice. The row grows or shrinks like the
/// windows open and close (`anim`): unfolding decelerates, folding accelerates, and the flyout
/// follows its height.
fn toggle_options(window: HWND, key: String) {
    // A fold under way: finish the other device's at once, reverse this one's from where it is.
    let running = FOLD_ANIM.with(|anim| anim.borrow_mut().take());
    let mut from = if expanded(&key) { 1.0 } else { 0.0 };
    let mut open = !expanded(&key);
    if let Some((other, part, opening)) = running {
        crate::anim::cancel(FOLD_ANIM_ID);
        if other == key {
            from = part;
            open = !opening;
        } else if !opening {
            EXPANDED.with(|set| {
                set.borrow_mut().remove(&other);
            });
        }
    }
    // Unfolding: drawn from the start; folding: until the end.
    EXPANDED.with(|set| {
        set.borrow_mut().insert(key.clone());
    });
    HOVER.set(usize::MAX);
    FOLD_ANIM.with(|anim| *anim.borrow_mut() = Some((key.clone(), from, open)));
    let (ms, finished) = if open { (crate::anim::OPEN_MS, key.clone()) } else { (crate::anim::CLOSE_MS, key.clone()) };
    crate::anim::run_keyed(
        FOLD_ANIM_ID,
        ms,
        move |t| {
            let part = if open { from + (1.0 - from) * crate::anim::decelerate(t) } else { from * (1.0 - crate::anim::accelerate(t)) };
            FOLD_ANIM.with(|anim| {
                if let Some(state) = anim.borrow_mut().as_mut() {
                    state.1 = part;
                }
            });
            if is_open() {
                fit_to_content(window);
            }
        },
        move || {
            FOLD_ANIM.with(|anim| *anim.borrow_mut() = None);
            if !open {
                EXPANDED.with(|set| {
                    set.borrow_mut().remove(&finished);
                });
            }
            if is_open() {
                fit_to_content(window);
            }
        },
    );
    emit(Action::SetExpanded { key, open });
}

/// Moves the pointer-speed slider to `x`; `save` on release (the live value while dragging).
fn slide_speed(window: HWND, x: i32, (left, right): (i32, i32), save: bool) {
    let speed = gearbar::pointer::speed_at(x, left, right);
    let mut state = POINTER.get();
    if state.speed != speed || save {
        gearbar::pointer::set_speed(speed, save);
        state.speed = speed;
        POINTER.set(state);
        unsafe {
            let _ = InvalidateRect(Some(window), None, false);
        }
    }
}

/// The headphones and microphone pills under an audio device's name, from its row's `top` (the
/// end of the device line). A pill toggles mute; its end, past a divider, is "Allow / Don't allow".
fn draw_audio_row(
    hdc: HDC,
    font: HFONT,
    top: i32,
    reading: &DeviceStatus,
    client_w: i32,
    device_audio: &DeviceAudio,
    hover: Option<RECT>,
    surface: u32,
    tips: &mut Vec<TipHit>,
) -> Vec<AudioHit> {
    let mut hits = Vec::new();
    // Button colours over what lies under them (a hovered row is a step lighter, so are they).
    let (button, button_hover, stroke) =
        (on_surface(theme().button, surface), on_surface(theme().card_hover, surface), on_surface(theme().divider, surface));
    unsafe {
        let _ = SelectObject(hdc, font.into());
        // Pills sit a grid step below the status line and as far above the row's end.
        let pill_top = top + s(AUDIO_ROW) - s(PILL_H) - s(PAD);
        let center = pill_top + s(PILL_H) / 2;
        // Full width: from the left margin (the device icon's edge) to the right one (the battery's).
        let mut x = s(PAD);
        let parts = [
            (Flow::Output, device_audio.output, reading.icon().sound_output(), output_label(reading)),
            (Flow::Input, device_audio.input, Icon::Microphone, tr("Microphone")),
        ];
        // Equal halves, so both "Don't allow" buttons sit at the same place in their half.
        let count = parts.iter().filter(|p| p.1.is_some()).count() as i32;
        let span = client_w - s(PAD) - x;
        let width = (span - (count - 1).max(0) * s(PILL_GAP)) / count.max(1);
        for (flow, state, icon, label) in parts {
            let Some(state) = state else { continue };
            let label = fit_name(hdc, &label, width - pill_width(0));
            let pair = RECT { left: x, top: pill_top, right: x + width, bottom: pill_top + s(PILL_H) };
            let allow = RECT { left: pair.right - allow_width(), ..pair };
            let main = RECT { right: allow.left - s(PAIR_GAP), ..pair };
            // Muted: the whole button turns tonal red (a soft red fill, red content). Otherwise the
            // usual button.
            let muted = state.muted == Some(true);
            // Asleep or off: Windows may still list its endpoint, but there is nothing to mute.
            let usable = state.live && !state.disallowed && device_online(reading);
            let red = usable && muted;
            let tonal_red = |hovered: bool| blend(button, crate::fluent::rgb(critical()), if hovered { 0.30 } else { 0.20 });
            let red_stroke = blend(button, crate::fluent::rgb(critical()), 0.35);
            let main_fill = if red {
                tonal_red(hover == Some(main))
            } else if hover == Some(main) {
                button_hover
            } else {
                button
            };
            let main_stroke = if red { red_stroke } else { stroke };
            crate::fluent::outline_round(hdc, main, s(4), main_fill, main_stroke);
            // "Don't allow" is tonal red with its sign while in force; allowed shows a check mark.
            let allow_fill = if state.disallowed {
                tonal_red(hover == Some(allow))
            } else if hover == Some(allow) {
                button_hover
            } else {
                button
            };
            crate::fluent::outline_round(hdc, allow, s(4), allow_fill, if state.disallowed { red_stroke } else { stroke });

            // Content: red when muted; struck out when muted or not allowed; dimmed when not
            // allowed or the device is off.
            let icon_color = if !usable {
                COLORREF(theme().icon_muted)
            } else if red {
                colorref(critical())
            } else {
                COLORREF(theme().icon)
            };
            // Icon and label centred together in the button.
            let content = s(EYE_SIZE) + s(ICON_TEXT_GAP) + measure_text(hdc, &label);
            let icon_x = main.left + (main.right - main.left - content) / 2;
            let icon_y = center - s(EYE_SIZE) / 2;
            icons::draw(hdc, icon, icon_x, icon_y, s(EYE_SIZE), icon_color);
            if muted || state.disallowed {
                icons::strike(hdc, icon_x, icon_y, s(EYE_SIZE), icon_color, main_fill);
            }
            SetTextColor(hdc, if red { icon_color } else { COLORREF(if usable { theme().text } else { theme().text_muted }) });
            let text = wide(&label);
            let _ = TextOutW(hdc, icon_x + s(EYE_SIZE) + s(ICON_TEXT_GAP), ui_fonts::cap_centered_y(hdc, center), &text);

            let (allow_icon, allow_color) =
                if state.disallowed { (Icon::Blocked, colorref(critical())) } else { (Icon::Check, COLORREF(theme().icon)) };
            let glyph = s(EYE_SIZE);
            icons::draw(hdc, allow_icon, allow.left + (allow_width() - glyph) / 2, center - glyph / 2, glyph, allow_color);

            let main_tip = if state.disallowed {
                tr("Not allowed in Windows")
            } else if !state.live || !device_online(reading) {
                tr("Turn the device on to mute it")
            } else if muted {
                tr("Unmute")
            } else {
                tr("Mute")
            };
            tips.push(TipHit { rect: main, tip: main_tip });
            tips.push(TipHit { rect: allow, tip: if state.disallowed { tr("Allow in Windows") } else { tr("Don't allow in Windows") } });
            hits.push(AudioHit { rect: main, flow, allow: false });
            hits.push(AudioHit { rect: allow, flow, allow: true });
            x = pair.right + s(PILL_GAP);
        }
    }
    hits
}

/// The icon picker's inner padding and search box height.
const PICKER_INSET: i32 = 8;
const SEARCH_H: i32 = 32;
const SEARCH_ID: isize = 1002;

fn picker_key() -> Option<String> {
    PICKER.with(|p| p.borrow().as_ref().map(|picker| picker.key.clone()))
}

/// Whether the icon picker is up (a picker folding away no longer takes clicks).
fn picker_open() -> bool {
    PICKER.with(|p| p.borrow().is_some()) && !matches!(PICKER_ANIM.get(), Some((_, false)))
}

/// The icon picker's animation's id among `anim`'s.
const PICKER_ANIM_ID: HWND = HWND(0xF020 as *mut core::ffi::c_void);

/// Unfolds (`open`) or folds the icon picker's card from where it is, like every dropdown: from
/// the device icon outwards, decelerating in and accelerating out. `done` runs at the end.
fn animate_picker(window: HWND, open: bool, done: impl FnOnce() + 'static) {
    let from = PICKER_ANIM.get().map_or(if open { 0.0 } else { 1.0 }, |(part, _)| part);
    PICKER_ANIM.set(Some((from, open)));
    crate::anim::run_keyed(
        PICKER_ANIM_ID,
        if open { crate::anim::OPEN_MS } else { crate::anim::CLOSE_MS },
        move |t| {
            let part = if open { from + (1.0 - from) * crate::anim::decelerate(t) } else { from * (1.0 - crate::anim::accelerate(t)) };
            PICKER_ANIM.set(Some((part, open)));
            if is_open() {
                unsafe {
                    let _ = InvalidateRect(Some(window), None, false);
                }
            }
        },
        move || {
            PICKER_ANIM.set(None);
            done();
        },
    );
}

/// Height of the icon picker's card for a flyout `client_w` wide.
fn picker_card_height(client_w: i32) -> i32 {
    let (_, _, grid_h) = picker_grid(client_w);
    2 * s(PICKER_INSET) + s(SEARCH_H) + s(PICKER_INSET) + grid_h + s(PICKER_INSET) + s(PILL_H)
}

/// Columns, gap and height of the icon grid: 28 px icon buttons, as many as fit with at least
/// a 4 px gap, the gap then spread so the grid fills the card's width.
fn picker_grid(client_w: i32) -> (i32, i32, i32) {
    let inner = client_w - 2 * s(PAD) - 2 * s(PICKER_INSET);
    let cell = s(PILL_H);
    let columns = ((inner + s(PAIR_GAP)) / (cell + s(PAIR_GAP))).max(2);
    let gap = (inner - columns * cell) / (columns - 1);
    let count = gearbar::device_icons::CHOICES.len() as i32;
    let rows = (count + columns - 1) / columns;
    (columns, gap, rows * cell + (rows - 1) * gap)
}

/// The card opens under the device icon; above it when there is no room below but room above.
/// With room on neither side it still opens below and the flyout grows (see `content_height`).
fn picker_top(plate: RECT, height: i32, client_h: i32) -> i32 {
    let below = plate.bottom + s(PAIR_GAP);
    let above = plate.top - s(PAIR_GAP) - height;
    if below + height <= client_h - s(PAIR_GAP) || above < s(PAIR_GAP) { below } else { above }
}

fn picker_layout(plate: RECT, client_w: i32, client_h: i32) -> PickerLayout {
    let height = picker_card_height(client_w);
    let top = picker_top(plate, height, client_h);
    let card = RECT { left: s(PAD), top, right: client_w - s(PAD), bottom: top + height };
    let left = card.left + s(PICKER_INSET);
    let right = card.right - s(PICKER_INSET);
    let search = RECT { left, top: top + s(PICKER_INSET), right, bottom: top + s(PICKER_INSET) + s(SEARCH_H) };
    let (columns, gap, grid_h) = picker_grid(client_w);
    let cell = s(PILL_H);
    let spare = (right - left) - columns * cell;
    let grid_top = search.bottom + s(PICKER_INSET);
    let cells = (0..gearbar::device_icons::CHOICES.len() as i32)
        .map(|index| {
            let (row, column) = (index / columns, index % columns);
            // The spare width spread over the gaps, so the last column ends at the card's padding.
            let x = left + column * cell + column * spare / (columns - 1);
            let y = grid_top + row * (cell + gap);
            RECT { left: x, top: y, right: x + cell, bottom: y + cell }
        })
        .collect();
    let auto_top = grid_top + grid_h + s(PICKER_INSET);
    let auto = RECT { left, top: auto_top, right, bottom: auto_top + s(PILL_H) };
    PickerLayout { card, search, cells, auto }
}

/// Where `key`'s row starts in the list (as `render` lays it out).
fn row_top_of(readings: &[DeviceStatus], audio: &HashMap<String, DeviceAudio>, key: &str) -> Option<i32> {
    let mut y = s(HEADER) - LIST_SCROLL.get();
    let mut previous_group = None;
    for reading in readings {
        let group = group_of(reading);
        if previous_group != Some(group) {
            previous_group = Some(group);
            if group == OFFLINE_GROUP {
                y += lights_height();
            }
            y += s(GROUP_H);
        }
        if !row_shown(reading) {
            continue;
        }
        if reading.key == key {
            return Some(y);
        }
        y += row_height(audio, reading);
    }
    None
}

/// The icon picker: a card with a search box, every icon that matches it (the device's own
/// marked in the accent colour when the user picked it) and "Detect automatically".
fn draw_icon_picker(
    hdc: HDC,
    font: HFONT,
    _icons: HFONT,
    layout: &PickerLayout,
    reading: &DeviceStatus,
    custom: bool,
    query: &str,
    hover: Option<RECT>,
    tips: &mut Vec<TipHit>,
) -> Vec<PickHit> {
    let mut hits = Vec::new();
    let surface = theme().cascade_bg;
    let (button, button_hover, stroke) =
        (on_surface(theme().button, surface), on_surface(theme().card_hover, surface), on_surface(theme().divider, surface));
    let accent = crate::fluent::rgb(crate::theme::accent_rgb_on(theme().light));
    let glyph = s(EYE_SIZE);
    // A button: the usual fill, the hover fill, or tonal accent when it is the current choice.
    let button = |hdc: HDC, rect: RECT, selected: bool| {
        let hovered = hover == Some(rect);
        let fill = if selected {
            blend(button, accent, if hovered { 0.30 } else { 0.20 })
        } else if hovered {
            button_hover
        } else {
            button
        };
        let stroke = if selected { blend(button, accent, 0.35) } else { stroke };
        crate::fluent::outline_round(hdc, rect, s(4), fill, stroke);
    };
    unsafe {
        fill_soft_drop_shadow(hdc, layout.card, s(8));
        crate::fluent::outline_round(hdc, layout.card, s(8), theme().cascade_bg, stroke);
        // The search box; its EDIT sits right of the magnifier (see `place_search_edit`).
        let search = layout.search;
        crate::fluent::outline_round(hdc, search, s(4), theme().edit_bg, stroke);
        let mid = (search.top + search.bottom) / 2;
        icons::draw(hdc, Icon::Search, search.left + s(PICKER_INSET), mid - glyph / 2, glyph, COLORREF(theme().icon_muted));

        let _ = SelectObject(hdc, font.into());
        let found: Vec<&gearbar::device_icons::Choice> =
            gearbar::device_icons::CHOICES.iter().filter(|choice| gearbar::device_icons::matches(choice, query)).collect();
        if found.is_empty() {
            let first = layout.cells[0];
            let center = (first.top + layout.auto.top - s(PICKER_INSET)) / 2;
            let text = tr("Nothing found");
            SetTextColor(hdc, COLORREF(theme().text_muted));
            let _ = TextOutW(
                hdc,
                (layout.card.left + layout.card.right - measure_text(hdc, &text)) / 2,
                ui_fonts::cap_centered_y(hdc, center),
                &wide(&text),
            );
        }
        for (choice, &rect) in found.iter().zip(&layout.cells) {
            // The device's current icon, picked or detected.
            let selected = reading.icon() == choice.icon;
            button(hdc, rect, selected);
            let color = if selected { COLORREF(accent) } else { COLORREF(theme().icon) };
            icons::draw_device(
                hdc,
                choice.icon,
                rect.left + (rect.right - rect.left - glyph) / 2,
                rect.top + (rect.bottom - rect.top - glyph) / 2,
                glyph,
                color,
            );
            tips.push(TipHit { rect, tip: tr(choice.label) });
            hits.push(PickHit { rect, id: Some(choice.id) });
        }

        // "Detect automatically": icon and label centred, current while the user picked nothing.
        let auto = layout.auto;
        button(hdc, auto, !custom);
        let label = tr("Detect automatically");
        let content = glyph + s(ICON_TEXT_GAP) + measure_text(hdc, &label);
        let x = (auto.left + auto.right - content) / 2;
        let center = (auto.top + auto.bottom) / 2;
        let color = if custom { theme().icon } else { accent };
        icons::draw(hdc, Icon::Refresh, x, center - glyph / 2, glyph, COLORREF(color));
        SetTextColor(hdc, COLORREF(if custom { theme().text } else { accent }));
        let _ = TextOutW(hdc, x + glyph + s(ICON_TEXT_GAP), ui_fonts::cap_centered_y(hdc, center), &wide(&label));
        hits.push(PickHit { rect: auto, id: None });
    }
    hits
}

/// Open the icon picker for `key` (the device whose icon plate is `plate`), focus its search box.
fn open_picker(window: HWND, key: &str) {
    cancel_edit();
    destroy_picker();
    close_settings_panel();
    ROW_DRAG.with(|d| *d.borrow_mut() = None);
    INSERT_Y.set(-1);
    BUTTON_HOVER.set(None);
    HOVER.set(usize::MAX);
    unsafe {
        if GetCapture() == window {
            let _ = ReleaseCapture();
        }
        let font = ui_fonts::ui_regular(-s(14));
        let instance = GetModuleHandleW(None).ok();
        // Shown once the card has unfolded (a system EDIT cannot be clipped like the drawing).
        let style = WINDOW_STYLE(WS_CHILD.0 | ES_AUTOHSCROLL as u32 | ES_LEFT as u32);
        let Ok(edit) = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            WC_EDITW,
            None,
            style,
            0,
            0,
            0,
            0,
            Some(window),
            Some(HMENU(SEARCH_ID as *mut _)),
            instance.map(|h| h.into()),
            None,
        ) else {
            let _ = DeleteObject(font.into());
            return;
        };
        SendMessageW(edit, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));
        // Placeholder text (common controls 6).
        let cue = wide(&tr("Search"));
        SendMessageW(edit, EM_SETCUEBANNER, Some(WPARAM(1)), Some(LPARAM(cue.as_ptr() as isize)));
        let prev = SetWindowLongPtrW(edit, GWLP_WNDPROC, edit_subclass as *const () as usize as isize);
        EDIT_PREV.set(prev);
        crate::fluent::make_child_solid(edit);
        PICKER.with(|p| *p.borrow_mut() = Some(IconPicker { key: key.to_owned(), query: String::new(), edit, font }));
        fit_to_content(window);
        // Lay the card out now (the paint after this one would be too late for the first frame).
        let mut client = RECT::default();
        let _ = GetClientRect(window, &mut client);
        let plate = VIEW
            .with(|v| {
                let view = v.borrow();
                let view = view.as_ref()?;
                row_top_of(&view.readings, &view.audio, key)
            })
            .map(kind_icon_rect);
        if let Some(plate) = plate {
            let layout = picker_layout(plate, client.right, client.bottom);
            PICKER_SEARCH.set(Some(layout.search));
            place_search_edit(window);
        }
        let _ = InvalidateRect(Some(window), None, false);
        animate_picker(window, true, move || {
            if PICKER.with(|p| p.borrow().as_ref().is_some_and(|picker| picker.edit == edit)) {
                let _ = ShowWindow(edit, SW_SHOW);
                let _ = SetFocus(Some(edit));
                // The flyout paints while the box shows (`use_layered_updates`).
                let _ = InvalidateRect(Some(window), None, false);
            }
        });
    }
}

/// Keep the search EDIT inside the search box drawn by `render` (right of the magnifier).
fn place_search_edit(window: HWND) {
    let Some(edit) = PICKER.with(|p| p.borrow().as_ref().map(|picker| picker.edit)) else { return };
    let Some(search) = PICKER_SEARCH.get() else { return };
    unsafe {
        let font = PICKER.with(|p| p.borrow().as_ref().map(|picker| picker.font)).unwrap_or_default();
        let hdc = GetDC(Some(window));
        let previous = SelectObject(hdc, font.into());
        let mut metrics = TEXTMETRICW::default();
        let _ = GetTextMetricsW(hdc, &mut metrics);
        let _ = SelectObject(hdc, previous);
        let _ = ReleaseDC(Some(window), hdc);
        let height = metrics.tmHeight;
        let left = search.left + s(PICKER_INSET) + s(EYE_SIZE) + s(ICON_TEXT_GAP);
        let rect = RECT {
            left,
            top: (search.top + search.bottom - height) / 2,
            right: search.right - s(PICKER_INSET),
            bottom: (search.top + search.bottom - height) / 2 + height,
        };
        let mut current = RECT::default();
        let _ = GetWindowRect(edit, &mut current);
        let mut origin = POINT { x: current.left, y: current.top };
        let _ = ScreenToClient(window, &mut origin);
        let size = (current.right - current.left, current.bottom - current.top);
        if origin.x != rect.left || origin.y != rect.top || size != (rect.right - rect.left, rect.bottom - rect.top) {
            let _ = MoveWindow(edit, rect.left, rect.top, rect.right - rect.left, rect.bottom - rect.top, true);
        }
    }
}

/// Close the icon picker without choosing.
fn destroy_picker() {
    let Some(picker) = PICKER.with(|p| p.borrow_mut().take()) else { return };
    unsafe {
        let prev = EDIT_PREV.get();
        if prev != 0 {
            let _ = SetWindowLongPtrW(picker.edit, GWLP_WNDPROC, prev);
            EDIT_PREV.set(0);
        }
        let _ = DestroyWindow(picker.edit);
        let _ = DeleteObject(picker.font.into());
    }
    PICKER_HITS.set(Vec::new());
    PICKER_CARD.set(None);
    PICKER_SEARCH.set(None);
    BUTTON_HOVER.set(None);
}

/// Close the icon picker and give the flyout its size and mouse back. False when none was open.
fn close_picker(window: HWND) -> bool {
    if !picker_open() {
        return false;
    }
    // Folds away, then goes; the flyout takes its mouse back at once.
    if let Some(edit) = PICKER.with(|p| p.borrow().as_ref().map(|picker| picker.edit)) {
        unsafe {
            let _ = ShowWindow(edit, SW_HIDE);
        }
    }
    PICKER_HITS.set(Vec::new());
    BUTTON_HOVER.set(None);
    unsafe {
        if !settings_is_open() && !cascade_is_open() {
            let _ = SetCapture(window);
        }
    }
    let key = picker_key();
    animate_picker(window, false, move || {
        // Unless another picker opened meanwhile.
        if picker_key() == key {
            destroy_picker();
        }
        if is_open() {
            fit_to_content(window);
        }
    });
    true
}

/// Pick an icon (`None`: back to automatic) for the device whose picker is open.
fn pick_icon(window: HWND, id: Option<&'static str>) {
    let Some(key) = picker_key() else { return };
    close_picker(window);
    emit(Action::SetDeviceIcon { key, icon: id.map(str::to_owned) });
}

/// Enter in the search box: the first icon found.
fn pick_first_found(window: HWND) {
    let first = PICKER_HITS.take();
    let id = first.iter().find(|hit| hit.id.is_some()).and_then(|hit| hit.id);
    PICKER_HITS.set(first);
    if let Some(id) = id {
        pick_icon(window, Some(id));
    }
}

/// The search box changed: filter the grid.
fn search_changed(window: HWND) {
    let Some(edit) = PICKER.with(|p| p.borrow().as_ref().map(|picker| picker.edit)) else { return };
    let query = read_edit_text(edit);
    PICKER.with(|p| {
        if let Some(picker) = p.borrow_mut().as_mut() {
            picker.query = query;
        }
    });
    BUTTON_HOVER.set(None);
    unsafe {
        let _ = InvalidateRect(Some(window), None, false);
    }
}

fn pick_hit_at(point: POINT) -> Option<PickHit> {
    let hits = PICKER_HITS.take();
    let hit = hits.iter().find(|hit| point_in_rect(point, hit.rect)).copied();
    PICKER_HITS.set(hits);
    hit
}

fn in_picker_card(point: POINT) -> bool {
    PICKER_CARD.get().is_some_and(|card| point_in_rect(point, card))
}

/// Size the flyout to its content. The edge nearer the work area's border stays put, so a flyout
/// over a bottom taskbar grows upwards; it never leaves the work area.
fn fit_to_content(window: HWND) {
    let Some(view) = VIEW.with(|v| v.borrow().clone()) else { return };
    unsafe {
        let mut rect = RECT::default();
        if GetWindowRect(window, &mut rect).is_err() {
            return;
        }
        let anchor = POINT { x: rect.left, y: rect.top };
        let (w, h) = flyout_size(anchor, &view.readings, &view.audio);
        let area = work_area_at(POINT { x: (rect.left + rect.right) / 2, y: (rect.top + rect.bottom) / 2 });
        let keep_bottom = area.bottom - rect.bottom < rect.top - area.top;
        let mut top = if keep_bottom { rect.bottom - h } else { rect.top };
        top = top.min(area.bottom - h).max(area.top);
        let left = rect.left.min(area.right - w).max(area.left);
        // Every frame of a fold lands here: the frame is drawn at the new size first and the
        // window resized right before it is shown (`paint_placed`); the DWM corner and shadow
        // settings outlive a resize.
        let changed = (left, top, w, h) != (rect.left, rect.top, rect.right - rect.left, rect.bottom - rect.top);
        paint_placed(window, &view, changed.then_some((left, top, w, h)));
    }
}

/// The headphones / microphone button part at `point`, with the device it belongs to.
fn audio_hit_at(point: POINT) -> Option<(String, AudioHit)> {
    let row = hit_row(point)?;
    let key = row.device_key.clone()?;
    row.audio.iter().find(|hit| point_in_rect(point, hit.rect)).map(|hit| (key, *hit))
}

/// Mute / unmute, or allow / don't allow, then read the state back from Windows.
fn click_audio(window: HWND, key: &str, hit: AudioHit) {
    let Some((reading, state)) = VIEW.with(|v| {
        let view = v.borrow();
        let view = view.as_ref()?;
        let reading = view.readings.iter().find(|r| r.key == key)?.clone();
        let state = view.audio.get(key)?.flow(hit.flow)?;
        Some((reading, state))
    }) else {
        return;
    };
    let owner = audio_owner(&reading);
    if hit.allow {
        audio::set_allowed(&owner, hit.flow, state.disallowed);
        if hit.flow == Flow::Input && reading.key.starts_with("bt:") {
            emit(Action::SetMicAllowed { key: reading.key.clone(), allowed: state.disallowed });
        }
    } else if state.live && !state.disallowed && device_online(&reading) {
        audio::set_muted(&owner, hit.flow, state.muted != Some(true));
    } else {
        return;
    }
    refresh_audio(window);
}

/// Re-reads the audio state of the listed devices; resizes when a device gained or lost its row.
fn refresh_audio(window: HWND) {
    let Some(readings) = VIEW.with(|v| v.borrow().as_ref().map(|view| view.readings.clone())) else { return };
    let fresh = read_audio(&readings);
    let resize = VIEW.with(|v| {
        let mut slot = v.borrow_mut();
        let Some(view) = slot.as_mut() else { return false };
        let resize = view.audio.keys().collect::<BTreeSet<_>>() != fresh.keys().collect::<BTreeSet<_>>();
        view.audio = fresh;
        resize
    });
    if resize {
        fit_to_content(window);
    }
    unsafe {
        let _ = InvalidateRect(Some(window), None, false);
    }
}

/// Keep the tips of what was just painted; the pointer's moves pick theirs (`track_tip`).
fn sync_tips(_owner: HWND, tips: &[TipHit]) {
    TIP_HITS.with(|slot| *slot.borrow_mut() = tips.to_vec());
}

/// Show the tip of whatever is under `point` (client coordinates of the flyout), in our style.
fn track_tip(window: HWND, point: POINT) {
    let target = TIP_HITS.with(|slot| {
        slot.borrow().iter().rev().find(|hit| point_in_rect(point, hit.rect)).map(|hit| {
            let mut corners = [POINT { x: hit.rect.left, y: hit.rect.top }, POINT { x: hit.rect.right, y: hit.rect.bottom }];
            unsafe {
                for corner in &mut corners {
                    let _ = ClientToScreen(window, corner);
                }
            }
            (RECT { left: corners[0].x, top: corners[0].y, right: corners[1].x, bottom: corners[1].y }, hit.tip.clone())
        })
    });
    crate::tooltip::track(window, target);
}

/// Colour of a low device's icon, status and LOW chip: coral, or in the Windows 11 style the
/// level colour (yellow while draining, red when nearly empty) so the row matches its battery.
fn low_rgb(reading: &DeviceStatus) -> [u8; 3] {
    crate::theme::level_rgb(reading.percent, false, theme().light).unwrap_or_else(critical)
}

/// Low-battery / cancel red: coral, or WinUI critical in the Windows 11 style.
fn critical() -> [u8; 3] {
    crate::theme::critical_rgb()
}

fn colorref(rgb: [u8; 3]) -> COLORREF {
    COLORREF(u32::from(rgb[0]) | (u32::from(rgb[1]) << 8) | (u32::from(rgb[2]) << 16))
}

fn theme() -> crate::theme::Palette {
    crate::theme::get()
}

fn reset_edit_brush() {
    let brush = EDIT_BRUSH.get();
    if brush.is_invalid() {
        return;
    }
    unsafe {
        let _ = DeleteObject(brush.into());
    }
    EDIT_BRUSH.set(HBRUSH(std::ptr::null_mut()));
}

fn fill_hover(hdc: HDC, y: i32, height: i32, width: i32) {
    fill_row_bg(hdc, y, height, width, theme().hover);
}

fn fill_selected(hdc: HDC, y: i32, height: i32, width: i32) {
    fill_row_bg(hdc, y, height, width, theme().selected);
}

fn fill_row_bg(hdc: HDC, y: i32, height: i32, width: i32, color: u32) {
    // WinUI list item: inset rounded fill.
    let rect = RECT { left: s(4), top: y + s(2), right: width - s(4), bottom: y + height - s(2) };
    crate::fluent::fill_round(hdc, rect, s(4), color);
}

/// Dim insert hole where the dragged row currently belongs in the live order.
fn fill_drag_placeholder(hdc: HDC, y: i32, height: i32, width: i32) {
    unsafe {
        let inset = s(6);
        let hole = RECT { left: inset, top: y + s(4), right: width - inset, bottom: y + height - s(4) };
        let brush = CreateSolidBrush(COLORREF(theme().drag_hole));
        let pen = CreatePen(PS_SOLID, 1, COLORREF(theme().drag_hole));
        let old_brush = SelectObject(hdc, brush.into());
        let old_pen = SelectObject(hdc, pen.into());
        let radius = s(10).max(2);
        let _ = RoundRect(hdc, hole.left, hole.top, hole.right, hole.bottom, radius, radius);
        let _ = SelectObject(hdc, old_brush);
        let _ = SelectObject(hdc, old_pen);
        let _ = DeleteObject(brush.into());
        let _ = DeleteObject(pen.into());
    }
}

/// Soft transparent feathered shadow (alpha-blended — never an opaque slab).
fn fill_soft_drop_shadow(hdc: HDC, card: RECT, radius: i32) {
    soft_shadow::draw(hdc, card, radius, s(SHADOW_FEATHER), s(4));
}

/// Elevated row that tracks the cursor during reorder.
fn draw_floating_drag_row(
    hdc: HDC,
    title: HFONT,
    body: HFONT,
    pct_font: HFONT,
    chip_font: HFONT,
    icons: HFONT,
    icons_sm: HFONT,
    y: i32,
    client_w: i32,
    reading: &DeviceStatus,
    strip_visible: bool,
    low: bool,
    device_audio: Option<&DeviceAudio>,
) {
    unsafe {
        let row_h = s(ROW)
            + if expanded(&reading.key) {
                device_audio.map_or(0, |_| s(AUDIO_ROW)) + if is_mouse(reading) { 2 * s(AUDIO_ROW) } else { 0 }
            } else {
                0
            };
        let inset = s(4);
        let card = RECT { left: inset, top: y, right: client_w - inset, bottom: y + row_h };
        let radius = s(12).max(2);
        // Soft transparent feathered shadow — never an opaque slab.
        fill_soft_drop_shadow(hdc, card, radius);

        let card_brush = CreateSolidBrush(COLORREF(theme().drag_float));
        let card_pen = CreatePen(PS_SOLID, 1, COLORREF(theme().drag_float));
        let old_brush = SelectObject(hdc, card_brush.into());
        let old_pen = SelectObject(hdc, card_pen.into());
        let _ = RoundRect(hdc, card.left, card.top, card.right, card.bottom, radius, radius);
        let _ = SelectObject(hdc, old_brush);
        let _ = SelectObject(hdc, old_pen);
        let _ = DeleteObject(card_brush.into());
        let _ = DeleteObject(card_pen.into());

        let unfolded = expanded(&reading.key);
        let has = device_audio.is_some() || is_mouse(reading) || can_disconnect(reading);
        let _ = draw_device(
            hdc,
            title,
            body,
            pct_font,
            chip_font,
            icons,
            icons_sm,
            y,
            client_w,
            reading,
            strip_visible,
            false,
            low,
            has.then_some(unfolded),
        ); // floating drag: tips unused
        if unfolded {
            let mut line = y + s(ROW);
            if let Some(device_audio) = device_audio {
                let _ = draw_audio_row(hdc, body, line, reading, client_w, device_audio, None, theme().drag_float, &mut Vec::new());
                line += s(AUDIO_ROW);
            }
            if is_mouse(reading) {
                let _ = draw_mouse_options(hdc, body, line, client_w, None, theme().drag_float, &mut Vec::new());
                line += 2 * s(AUDIO_ROW);
            }
            if can_disconnect(reading) {
                let _ = draw_bluetooth_row(hdc, body, line, client_w, reading, None, theme().drag_float, &mut Vec::new());
            }
        }
    }
}

fn point_in_rect(point: POINT, rect: RECT) -> bool {
    point.x >= rect.left && point.x < rect.right && point.y >= rect.top && point.y < rect.bottom
}

fn emit(action: Action) {
    if let Some(tx) = ACTION_TX.take() {
        let _ = tx.send(action);
        ACTION_TX.set(Some(tx));
    }
}

fn client_point(lparam: LPARAM) -> POINT {
    POINT { x: (lparam.0 & 0xffff) as i16 as i32, y: (lparam.0 >> 16) as i16 as i32 }
}

fn editing() -> bool {
    EDIT.with(|e| e.borrow().is_some())
}

fn edit_brush() -> HBRUSH {
    let brush = EDIT_BRUSH.get();
    if !brush.is_invalid() {
        return brush;
    }
    let created = unsafe { CreateSolidBrush(COLORREF(theme().edit_bg)) };
    EDIT_BRUSH.set(created);
    created
}

fn destroy_edit(_emit_cancel: bool) {
    let state = EDIT.with(|e| e.borrow_mut().take());
    let Some(state) = state else { return };
    unsafe {
        if !state.hwnd.is_invalid() {
            let prev = EDIT_PREV.get();
            if prev != 0 {
                let _ = SetWindowLongPtrW(state.hwnd, GWLP_WNDPROC, prev);
                EDIT_PREV.set(0);
            }
            let _ = DestroyWindow(state.hwnd);
        }
        let _ = DeleteObject(state.font.into());
    }
    let parent = WINDOW.get();
    if !parent.is_invalid() {
        unsafe {
            let _ = InvalidateRect(Some(parent), None, false);
            if !settings_is_open() && !cascade_is_open() {
                let _ = SetCapture(parent);
            }
        }
    }
}

fn read_edit_text(hwnd: HWND) -> String {
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; len as usize + 1];
        let n = GetWindowTextW(hwnd, &mut buf);
        if n <= 0 {
            return String::new();
        }
        String::from_utf16_lossy(&buf[..n as usize])
    }
}

fn save_edit() {
    let (key, name) = EDIT.with(|e| {
        let state = e.borrow();
        let Some(state) = state.as_ref() else { return (None, String::new()) };
        (Some(state.key.clone()), read_edit_text(state.hwnd))
    });
    let Some(key) = key else { return };
    destroy_edit(false);
    emit(Action::RenameDevice { key, name });
}

fn cancel_edit() {
    destroy_edit(false);
}

fn name_edit_rect(row_top: i32, client_w: i32) -> RECT {
    // Over the name line, measured with the fonts the row is painted with.
    let (name_y, name_h) = unsafe {
        let hdc = CreateCompatibleDC(None);
        let title = ui_fonts::ui_semibold(-s(15));
        let body = ui_fonts::ui_regular(-s(13));
        let (name_y, _, _) = row_text(hdc, title, body, row_top);
        let _ = SelectObject(hdc, title.into());
        let mut metrics = TEXTMETRICW::default();
        let _ = GetTextMetricsW(hdc, &mut metrics);
        let _ = DeleteObject(title.into());
        let _ = DeleteObject(body.into());
        let _ = DeleteDC(hdc);
        (name_y, metrics.tmHeight)
    };
    let (_, _, _, text_right) = action_cluster_x(client_w);
    let text_left = text_column();
    let text_max = (text_right - text_left).max(s(24));
    RECT { left: text_left, top: name_y - s(3), right: text_left + text_max, bottom: name_y + name_h + s(3) }
}

fn begin_edit(window: HWND, key: &str, name: &str, row_top: i32) {
    cancel_edit();
    close_settings_panel();
    ROW_DRAG.with(|d| *d.borrow_mut() = None);
    INSERT_Y.set(-1);
    unsafe {
        if GetCapture() == window {
            let _ = ReleaseCapture();
        }
        let mut client = RECT::default();
        if GetClientRect(window, &mut client).is_err() {
            return;
        }
        let rect = name_edit_rect(row_top, client.right);
        let instance = GetModuleHandleW(None).ok();
        let font = ui_fonts::ui_semibold(-s(14));
        let style = WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | ES_AUTOHSCROLL as u32 | ES_LEFT as u32);
        let Ok(edit) = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            WC_EDITW,
            None,
            style,
            rect.left,
            rect.top,
            (rect.right - rect.left).max(s(40)),
            (rect.bottom - rect.top).max(s(18)),
            Some(window),
            Some(HMENU(EDIT_ID as *mut _)),
            instance.map(|h| h.into()),
            None,
        ) else {
            let _ = DeleteObject(font.into());
            return;
        };
        SendMessageW(edit, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));
        let text = wide(name);
        let _ = SetWindowTextW(edit, PCWSTR(text.as_ptr()));
        SendMessageW(edit, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
        let prev = SetWindowLongPtrW(edit, GWLP_WNDPROC, edit_subclass as *const () as usize as isize);
        EDIT_PREV.set(prev);
        crate::fluent::make_child_solid(edit);
        EDIT.with(|e| *e.borrow_mut() = Some(EditState { key: key.to_owned(), hwnd: edit, font }));
        let _ = SetFocus(Some(edit));
        let _ = InvalidateRect(Some(window), None, false);
    }
}

unsafe extern "system" fn edit_subclass(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match message {
            WM_KEYDOWN if wparam.0 == VK_RETURN.0 as usize => {
                if let Ok(parent) = GetParent(hwnd) {
                    let _ = PostMessageW(Some(parent), WM_EDIT_SAVE, WPARAM(0), LPARAM(0));
                }
                return LRESULT(0);
            }
            WM_KEYDOWN if wparam.0 == VK_ESCAPE.0 as usize => {
                if let Ok(parent) = GetParent(hwnd) {
                    let _ = PostMessageW(Some(parent), WM_EDIT_CANCEL, WPARAM(0), LPARAM(0));
                }
                return LRESULT(0);
            }
            WM_GETDLGCODE => {
                return LRESULT((DLGC_WANTALLKEYS | DLGC_WANTCHARS | DLGC_WANTARROWS) as isize);
            }
            WM_CHAR if wparam.0 == VK_RETURN.0 as usize || wparam.0 == VK_ESCAPE.0 as usize => {
                return LRESULT(0);
            }
            _ => {}
        }
        let prev = EDIT_PREV.get();
        if prev != 0 {
            let proc: WNDPROC = Some(std::mem::transmute::<isize, unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT>(prev));
            CallWindowProcW(proc, hwnd, message, wparam, lparam)
        } else {
            DefWindowProcW(hwnd, message, wparam, lparam)
        }
    }
}

fn device_index_at(y: i32) -> Option<usize> {
    // Return ordinal among device rows only (skip header/footer chrome hits).
    let hits = HITS.take();
    let mut device_i = 0usize;
    let mut found = None;
    for hit in &hits {
        if hit.device_key.is_some() {
            if y >= hit.top && y < hit.bottom {
                found = Some(device_i);
                break;
            }
            device_i += 1;
        }
    }
    HITS.set(hits);
    found
}

fn dragging_row() -> bool {
    ROW_DRAG.with(|d| d.borrow().is_some())
}

fn begin_row_drag(key: String, point: POINT, row_top: i32) {
    ROW_DRAG.with(|d| {
        *d.borrow_mut() =
            Some(RowDrag { key, origin: point, cursor: point, started: Instant::now(), active: false, grab_offset_y: point.y - row_top })
    });
}

fn update_row_drag(window: HWND, point: POINT) -> bool {
    let activated = ROW_DRAG.with(|state| {
        let mut state = state.borrow_mut();
        let Some(drag) = state.as_mut() else { return false };
        drag.cursor = point;
        if !drag.active {
            let dx = (point.x - drag.origin.x).abs();
            let dy = (point.y - drag.origin.y).abs();
            if dx >= DRAG_THRESHOLD || dy >= DRAG_THRESHOLD || drag.started.elapsed() >= Duration::from_millis(450) {
                drag.active = true;
            }
        }
        drag.active
    });
    if !activated {
        return false;
    }
    if editing() {
        cancel_edit();
    }
    let key = ROW_DRAG.with(|d| d.borrow().as_ref().map(|drag| drag.key.clone())).unwrap_or_default();
    let Some(from) = VIEW.with(|v| v.borrow().as_ref().and_then(|view| view.readings.iter().position(|r| r.key == key))) else {
        return true;
    };
    let count = VIEW.with(|v| v.borrow().as_ref().map(|view| view.readings.len()).unwrap_or(0));
    if count == 0 {
        return true;
    }
    // Aim insert by the floating row's vertical center so the hole tracks the lift.
    let grab = ROW_DRAG.with(|d| d.borrow().as_ref().map(|drag| drag.grab_offset_y).unwrap_or(s(ROW) / 2));
    let aim_y = point.y - grab + s(ROW) / 2;
    let to = device_index_at(aim_y).unwrap_or_else(|| {
        // Between two sections (or lights) or past an end: after the rows above.
        let hits = HITS.take();
        let above = hits.iter().filter(|hit| hit.device_key.is_some() && hit.bottom <= aim_y).count();
        HITS.set(hits);
        above.min(count - 1)
    });
    // A device moves only inside its own section.
    let (first, last) = VIEW.with(|v| v.borrow().as_ref().map(|view| group_range(&view.readings, from))).unwrap_or((from, from));
    let to = to.clamp(first, last);
    if from != to {
        VIEW.with(|v| {
            let mut slot = v.borrow_mut();
            let Some(view) = slot.as_mut() else { return };
            if from >= view.readings.len() || to >= view.readings.len() {
                return;
            }
            let item = view.readings.remove(from);
            view.readings.insert(to, item);
        });
    }
    // Placeholder at the live slot replaces the old mint insert-line marker.
    INSERT_Y.set(-1);
    unsafe {
        let _ = InvalidateRect(Some(window), None, false);
    }
    true
}

fn finish_row_drag(window: HWND) -> Option<String> {
    let drag = ROW_DRAG.with(|d| d.borrow_mut().take());
    INSERT_Y.set(-1);
    let drag = drag?;
    if !drag.active {
        return Some(drag.key);
    }
    let order =
        VIEW.with(|v| v.borrow().as_ref().map(|view| view.readings.iter().map(|r| r.key.clone()).collect::<Vec<_>>())).unwrap_or_default();
    if !order.is_empty() {
        emit(Action::Reorder(order));
    }
    unsafe {
        let _ = InvalidateRect(Some(window), None, false);
        if !settings_is_open() && !cascade_is_open() && !editing() {
            let _ = SetCapture(window);
        }
    }
    None
}

fn point_in_hwnd(hwnd: HWND, screen: POINT) -> bool {
    if hwnd.is_invalid() {
        return false;
    }
    let mut rect = RECT::default();
    unsafe {
        if GetWindowRect(hwnd, &mut rect).is_err() {
            return false;
        }
    }
    screen.x >= rect.left && screen.x < rect.right && screen.y >= rect.top && screen.y < rect.bottom
}

fn point_inside_ui(screen: POINT) -> bool {
    point_in_hwnd(WINDOW.get(), screen)
        || point_in_hwnd(SETTINGS_HWND.get(), screen)
        || point_in_hwnd(MONITORS_HWND.get(), screen)
        || point_in_hwnd(LANGUAGES_HWND.get(), screen)
}

fn modal_keep_open() -> bool {
    unsafe {
        if chart::is_open() {
            return true;
        }
        let foreground = GetForegroundWindow();
        if foreground.is_invalid() {
            return false;
        }
        let mut buf = [0u16; 64];
        let n = GetClassNameW(foreground, &mut buf);
        let class = String::from_utf16_lossy(&buf[..n as usize]);
        class == "#32770" || class == "GearBarHistoryChart" || class == "GearBarSetupProgress" || class == "GearBarSetupPercent"
    }
}

fn close_if_clicked_outside() {
    unsafe {
        // Left or right button down outside the flyout (and settings/monitors) dismisses —
        // same as click-away; covers empty taskbar right-click while SetCapture is held.
        let left = (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16) & 0x8000 != 0;
        let right = (GetAsyncKeyState(VK_RBUTTON.0 as i32) as u16) & 0x8000 != 0;
        if !left && !right {
            return;
        }
        let mut cursor = POINT::default();
        if GetCursorPos(&mut cursor).is_err() {
            return;
        }
        if point_inside_ui(cursor) {
            return;
        }
        if modal_keep_open() {
            return;
        }
        // Never dismiss mid-drag — the cursor often leaves the card while reordering a row or
        // pulling a slider to its end.
        if dragging_row() || SLIDER_DRAG.with(|d| d.borrow().is_some()) {
            return;
        }
        if editing() {
            cancel_edit();
            return;
        }
        if let Some(window) = Some(WINDOW.get()).filter(|w| !w.is_invalid())
            && close_picker(window)
        {
            return;
        }
        if PINNED.get() {
            return;
        }
        close();
    }
}

fn hit_covers(hit: &RowHit, point: POINT) -> bool {
    if point.y < hit.top || point.y >= hit.bottom {
        return false;
    }
    if hit.right > hit.left { point.x >= hit.left && point.x < hit.right } else { true }
}

fn hover_row_at(point: POINT) -> usize {
    let hits = HITS.take();
    let index = hits.iter().position(|hit| hit.hoverable && hit_covers(hit, point)).unwrap_or(usize::MAX);
    HITS.set(hits);
    index
}

fn hit_row(point: POINT) -> Option<RowHit> {
    let hits = HITS.take();
    // Prefer the most specific (narrow) hit when header/footer segments overlap a full-width row.
    let hit = hits
        .iter()
        .filter(|hit| hit_covers(hit, point))
        .min_by_key(|hit| if hit.right > hit.left { hit.right - hit.left } else { i32::MAX / 4 })
        .cloned();
    HITS.set(hits);
    hit
}

fn is_settings_row(point: POINT) -> bool {
    hit_row(point).is_some_and(|hit| {
        hit.action.is_none() && hit.device_key.is_none() && hit.chrome.is_none() && hit.hoverable && point.y >= SETTINGS_ROW_TOP.get()
    })
}

fn update_hover(window: HWND, point: POINT) {
    let next = hover_row_at(point);
    let on_settings = is_settings_row(point);
    unsafe {
        if on_settings {
            let _ = KillTimer(Some(window), SETTINGS_CLOSE_TIMER);
            if !SETTINGS_ARMED.get() && !settings_is_open() {
                SETTINGS_ARMED.set(true);
                let _ = SetTimer(Some(window), SETTINGS_HOVER_TIMER, SETTINGS_HOVER_MS, None);
            }
        } else if !settings_is_open() {
            SETTINGS_ARMED.set(false);
            let _ = KillTimer(Some(window), SETTINGS_HOVER_TIMER);
        } else if !point_inside_ui({
            let mut c = POINT::default();
            let _ = GetCursorPos(&mut c);
            c
        }) {
            let _ = SetTimer(Some(window), SETTINGS_CLOSE_TIMER, SETTINGS_CLOSE_MS, None);
        }
    }
    // While the icon picker is open only its buttons light up (the list under it stays still).
    let (next, audio_hover) = if picker_open() {
        (usize::MAX, pick_hit_at(point).map(|hit| hit.rect))
    } else {
        let hover = audio_hit_at(point)
            .map(|(_, hit)| hit.rect)
            .or_else(|| option_hit_at(point).map(|hit| hit.rect()))
            .or_else(|| hit_row(point).and_then(|row| row.kind_icon).filter(|rect| point_in_rect(point, *rect)));
        (next, hover)
    };
    if HOVER.get() == next && BUTTON_HOVER.get() == audio_hover {
        return;
    }
    HOVER.set(next);
    BUTTON_HOVER.set(audio_hover);
    unsafe {
        let _ = InvalidateRect(Some(window), None, false);
    }
}

fn open_settings_panel() {
    if settings_is_open() {
        return;
    }
    let parent = WINDOW.get();
    if parent.is_invalid() {
        return;
    }
    let Some(_view) = VIEW.with(|v| v.borrow().clone()) else { return };
    unsafe {
        // Cascades must receive their own mouse input — never keep capture on the flyout.
        if GetCapture() == parent {
            let _ = ReleaseCapture();
        }
        let mut parent_rect = RECT::default();
        if GetWindowRect(parent, &mut parent_rect).is_err() {
            return;
        }
        let mut anchor = POINT { x: 0, y: SETTINGS_ROW_TOP.get() };
        let _ = ClientToScreen(parent, &mut anchor);
        let client_w = settings_panel_width();
        let client_h = settings_panel_height();
        let mut outer = RECT { left: 0, top: 0, right: client_w, bottom: client_h };
        let _ = AdjustWindowRectEx(&mut outer, WS_POPUP, false, WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE);
        let width = outer.right - outer.left;
        let height = outer.bottom - outer.top;
        let (x, y) = place_beside(parent_rect, width, height, anchor.y, cascade_prefer_right());
        let instance = GetModuleHandleW(None).ok();
        let Ok(window) = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            SETTINGS_CLASS,
            None,
            WS_POPUP,
            x,
            y,
            width,
            height,
            Some(parent),
            None,
            instance.map(|h| h.into()),
            None,
        ) else {
            return;
        };
        SETTINGS_HWND.set(window);
        crate::fluent::prepare_popup(window);
        SETTINGS_EXPANDED.set(false);
        let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
        let _ = SetWindowPos(window, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
        let _ = InvalidateRect(Some(window), None, false);
    }
}

fn open_monitors_panel() {
    if monitors_is_open() {
        return;
    }
    close_languages_panel();
    let settings = SETTINGS_HWND.get();
    if settings.is_invalid() {
        return;
    }
    let Some(view) = VIEW.with(|v| v.borrow().clone()) else { return };
    unsafe {
        if GetCapture() == WINDOW.get() {
            let _ = ReleaseCapture();
        }
        let mut parent_rect = RECT::default();
        if GetWindowRect(settings, &mut parent_rect).is_err() {
            return;
        }
        // Top-align with the settings panel / "Show widget on" first row (flush at y=0).
        let align_y = parent_rect.top;
        let client_w = monitors_panel_width();
        let client_h = monitors_panel_height(view.settings.monitors.len());
        let mut outer = RECT { left: 0, top: 0, right: client_w, bottom: client_h };
        let _ = AdjustWindowRectEx(&mut outer, WS_POPUP, false, WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE);
        let width = outer.right - outer.left;
        let height = outer.bottom - outer.top;
        let (x, y) = place_beside(parent_rect, width, height, align_y, cascade_prefer_right());
        let instance = GetModuleHandleW(None).ok();
        let Ok(window) = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            MONITORS_CLASS,
            None,
            WS_POPUP,
            x,
            y,
            width,
            height,
            Some(settings),
            None,
            instance.map(|h| h.into()),
            None,
        ) else {
            return;
        };
        MONITORS_HWND.set(window);
        SETTINGS_EXPANDED.set(true);
        let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
        let _ = SetWindowPos(window, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
        let _ = InvalidateRect(Some(window), None, false);
        let _ = InvalidateRect(Some(settings), None, false);
    }
}

fn toggle_monitors_panel() {
    if monitors_is_open() {
        close_monitors_panel();
        let settings = SETTINGS_HWND.get();
        if !settings.is_invalid() {
            unsafe {
                let _ = InvalidateRect(Some(settings), None, false);
            }
        }
    } else {
        open_monitors_panel();
    }
}

fn open_languages_panel() {
    if languages_is_open() {
        return;
    }
    close_monitors_panel();
    let settings = SETTINGS_HWND.get();
    if settings.is_invalid() {
        return;
    }
    let choices = gearbar::i18n::language_menu_choices();
    unsafe {
        if GetCapture() == WINDOW.get() {
            let _ = ReleaseCapture();
        }
        let mut parent_rect = RECT::default();
        if GetWindowRect(settings, &mut parent_rect).is_err() {
            return;
        }
        // The list's first row (below its top inset) lines up with the Language row.
        let mut anchor = POINT { x: 0, y: LANGUAGE_ROW_TOP.get() - menu_inset() };
        let _ = ClientToScreen(settings, &mut anchor);
        let client_w = languages_panel_width();
        let client_h = languages_panel_height(choices.len());
        let mut outer = RECT { left: 0, top: 0, right: client_w, bottom: client_h };
        let _ = AdjustWindowRectEx(&mut outer, WS_POPUP, false, WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE);
        let width = outer.right - outer.left;
        let height = outer.bottom - outer.top;
        let (x, y) = place_beside(parent_rect, width, height, anchor.y, cascade_prefer_right());
        let instance = GetModuleHandleW(None).ok();
        let Ok(window) = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            LANGUAGES_CLASS,
            None,
            WS_POPUP,
            x,
            y,
            width,
            height,
            Some(settings),
            None,
            instance.map(|h| h.into()),
            None,
        ) else {
            return;
        };
        LANGUAGES_HWND.set(window);
        SETTINGS_EXPANDED.set(true);
        let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
        let _ = SetWindowPos(window, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
        let _ = InvalidateRect(Some(window), None, false);
        let _ = InvalidateRect(Some(settings), None, false);
    }
}

fn toggle_languages_panel() {
    if languages_is_open() {
        close_languages_panel();
        let settings = SETTINGS_HWND.get();
        if !settings.is_invalid() {
            unsafe {
                let _ = InvalidateRect(Some(settings), None, false);
            }
        }
    } else {
        open_languages_panel();
    }
}

/// Paints a popup through a 32-bit DIB: `draw` renders into the memory DC (client-sized) and
/// the result goes to the window through the acrylic-aware `fluent::present`.
fn paint_popup(window: HWND, draw: impl FnOnce(HDC, RECT)) {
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
        draw(memory, client);
        crate::fluent::present(window, hdc, memory, bits, client.right, client.bottom);
        let _ = SelectObject(memory, previous);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(memory);
        let _ = ReleaseDC(Some(window), hdc);
    }
}

fn paint_settings(window: HWND) {
    let Some(view) = VIEW.with(|v| v.borrow().clone()) else { return };
    paint_popup(window, |memory, client| {
        let hits = render_settings(memory, client, &view);
        SETTINGS_HITS.set(hits);
    });
}

fn render_settings(memory: HDC, client: RECT, view: &View) -> Vec<SettingsHit> {
    let settings = &view.settings;
    let expanded = SETTINGS_EXPANDED.get();
    unsafe {
        let bg = CreateSolidBrush(COLORREF(theme().bg));
        let _ = FillRect(memory, &client, bg);
        let _ = DeleteObject(bg.into());
        let body = ui_fonts::ui_regular(-s(13));
        SetBkMode(memory, TRANSPARENT);

        let mut hits = Vec::new();
        let mut y = menu_inset();
        let hover = SETTINGS_HOVER.get();
        let _ = expanded;
        let rows = settings_rows(view);
        let cascade_right = settings.cascade_open_right;
        for (index, (item, label, checked, expandable, is_check, enabled, accent)) in rows.into_iter().enumerate() {
            if matches!(item, SettingsItem::ShowLanguage) {
                LANGUAGE_ROW_TOP.set(y);
            }
            if hover == index && enabled {
                fill_hover(memory, y, s(ACTION), client.right);
            }
            if is_check {
                // Windows 11 ToggleSwitch instead of a ✓ column.
                draw_settings_row(memory, body, y, &label, false, false, client.right);
                let right = client.right - s(PAD);
                crate::fluent::draw_toggle(memory, right, y + s(ACTION) / 2, checked, hover == index, s);
            } else if is_check || expandable {
                let side_open = match item {
                    SettingsItem::ShowWidgetOn => monitors_is_open(),
                    SettingsItem::ShowLanguage => languages_is_open(),
                    _ => false,
                };
                let _ = (side_open, cascade_right);
                draw_settings_row(memory, body, y, &label, checked, expandable, client.right);
            } else {
                let _ = SelectObject(memory, body.into());
                SetTextColor(
                    memory,
                    if !enabled {
                        COLORREF(theme().text_muted)
                    } else if accent {
                        crate::theme::chrome_accent()
                    } else {
                        COLORREF(theme().text)
                    },
                );
                let text_y = action_text_y(memory, y);
                let text = wide(&label);
                let _ = TextOutW(memory, s(PAD), text_y, &text);
            }
            hits.push(SettingsHit { top: y, bottom: y + s(ACTION), left: 0, right: 0, item });
            y += s(ACTION);
        }
        let _ = DeleteObject(body.into());
        hits
    }
}

/// A menu row: label at the left margin; its check mark or submenu chevron at the right margin,
/// where the other menus keep their switches.
fn draw_settings_row(hdc: HDC, font: HFONT, y: i32, label: &str, checked: bool, expandable: bool, width: i32) {
    unsafe {
        let _ = SelectObject(hdc, font.into());
        SetTextColor(hdc, COLORREF(theme().text));
        let text = wide(label);
        let _ = TextOutW(hdc, s(PAD), action_text_y(hdc, y), &text);
        let glyph = s(12);
        let glyph_x = width - s(PAD) - glyph;
        let glyph_y = y + (s(ACTION) - glyph) / 2;
        if checked {
            icons::draw(hdc, Icon::Check, glyph_x, glyph_y, glyph, crate::theme::chrome_accent());
        }
        if expandable {
            icons::draw(hdc, Icon::ChevronRight, glyph_x, glyph_y, glyph, COLORREF(theme().text_secondary));
        }
    }
}

fn settings_hit_at(y: i32) -> Option<SettingsHit> {
    let hits = SETTINGS_HITS.take();
    let hit = hits.iter().find(|hit| y >= hit.top && y < hit.bottom).cloned();
    SETTINGS_HITS.set(hits);
    hit
}

fn apply_settings_item(item: SettingsItem) {
    let busy = VIEW.with(|v| v.borrow().as_ref().map(|view| view.settings.busy).unwrap_or(false));
    match item {
        SettingsItem::ShowWidgetOn => toggle_monitors_panel(),
        SettingsItem::ShowLanguage => toggle_languages_panel(),
        SettingsItem::ToggleWidget => emit(Action::ToggleWidget),
        SettingsItem::ToggleStartup => emit(Action::ToggleStartup),
        SettingsItem::ToggleLight => emit(Action::ToggleLight),
        SettingsItem::ToggleOffline => emit(Action::ToggleOffline),
        SettingsItem::CycleLowBattery => emit(Action::CycleLowBattery),
        SettingsItem::CopyDeviceReport if !busy => {
            emit(Action::CopyDeviceReport);
            close();
        }
        SettingsItem::CheckUpdates if !busy => {
            emit(Action::CheckUpdates);
            close();
        }
        SettingsItem::Exit => {
            emit(Action::Exit);
            close();
        }
        SettingsItem::MonitorPlace { index, place } => {
            emit(Action::SetMonitorPlacement { index, place });
        }
        SettingsItem::LanguagePick { index } => {
            emit(Action::SetLanguage { index });
        }
        SettingsItem::CopyDeviceReport | SettingsItem::CheckUpdates => {}
    }
}
fn update_settings_hover(window: HWND, y: i32) {
    let hits = SETTINGS_HITS.take();
    let next = hits.iter().position(|hit| y >= hit.top && y < hit.bottom).unwrap_or(usize::MAX);
    let on_show_widget = hits.get(next).is_some_and(|hit| matches!(hit.item, SettingsItem::ShowWidgetOn));
    let on_language = hits.get(next).is_some_and(|hit| matches!(hit.item, SettingsItem::ShowLanguage));
    SETTINGS_HITS.set(hits);
    if SETTINGS_HOVER.get() != next {
        SETTINGS_HOVER.set(next);
        unsafe {
            let _ = InvalidateRect(Some(window), None, false);
        }
    }
    unsafe {
        let parent = WINDOW.get();
        if on_show_widget {
            if !parent.is_invalid() {
                let _ = KillTimer(Some(parent), SETTINGS_CLOSE_TIMER);
            }
            let _ = KillTimer(Some(window), LANGUAGES_HOVER_TIMER);
            if !point_in_hwnd(LANGUAGES_HWND.get(), {
                let mut cursor = POINT::default();
                let _ = GetCursorPos(&mut cursor);
                cursor
            }) {
                close_languages_panel();
            }
            if !monitors_is_open() {
                let _ = SetTimer(Some(window), MONITORS_HOVER_TIMER, SETTINGS_HOVER_MS, None);
            }
        } else if on_language {
            if !parent.is_invalid() {
                let _ = KillTimer(Some(parent), SETTINGS_CLOSE_TIMER);
            }
            let _ = KillTimer(Some(window), MONITORS_HOVER_TIMER);
            if !point_in_hwnd(MONITORS_HWND.get(), {
                let mut cursor = POINT::default();
                let _ = GetCursorPos(&mut cursor);
                cursor
            }) {
                close_monitors_panel();
            }
            if !languages_is_open() {
                let _ = SetTimer(Some(window), LANGUAGES_HOVER_TIMER, SETTINGS_HOVER_MS, None);
            }
        } else {
            let _ = KillTimer(Some(window), MONITORS_HOVER_TIMER);
            let _ = KillTimer(Some(window), LANGUAGES_HOVER_TIMER);
            let mut cursor = POINT::default();
            if GetCursorPos(&mut cursor).is_ok() {
                if !point_in_hwnd(MONITORS_HWND.get(), cursor) {
                    close_monitors_panel();
                }
                if !point_in_hwnd(LANGUAGES_HWND.get(), cursor) {
                    close_languages_panel();
                }
                let _ = InvalidateRect(Some(window), None, false);
            }
        }
    }
}

unsafe extern "system" fn settings_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match message {
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let _ = BeginPaint(window, &mut ps);
                paint_settings(window);
                let _ = EndPaint(window, &ps);
                LRESULT(0)
            }
            WM_MOUSEMOVE => {
                let point = client_point(lparam);
                let mut track =
                    TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: window, dwHoverTime: 0 };
                let _ = TrackMouseEvent(&mut track);
                let parent = WINDOW.get();
                if !parent.is_invalid() {
                    let _ = KillTimer(Some(parent), SETTINGS_CLOSE_TIMER);
                }
                update_settings_hover(window, point.y);
                LRESULT(0)
            }
            WM_TIMER if wparam.0 == MONITORS_HOVER_TIMER => {
                let _ = KillTimer(Some(window), MONITORS_HOVER_TIMER);
                let hits = SETTINGS_HITS.take();
                let on_show = hits.get(SETTINGS_HOVER.get()).is_some_and(|hit| matches!(hit.item, SettingsItem::ShowWidgetOn));
                SETTINGS_HITS.set(hits);
                if on_show {
                    open_monitors_panel();
                }
                LRESULT(0)
            }
            WM_TIMER if wparam.0 == LANGUAGES_HOVER_TIMER => {
                let _ = KillTimer(Some(window), LANGUAGES_HOVER_TIMER);
                let hits = SETTINGS_HITS.take();
                let on_language = hits.get(SETTINGS_HOVER.get()).is_some_and(|hit| matches!(hit.item, SettingsItem::ShowLanguage));
                SETTINGS_HITS.set(hits);
                if on_language {
                    open_languages_panel();
                }
                LRESULT(0)
            }
            WM_MOUSELEAVE => {
                let _ = KillTimer(Some(window), MONITORS_HOVER_TIMER);
                let _ = KillTimer(Some(window), LANGUAGES_HOVER_TIMER);
                SETTINGS_HOVER.set(usize::MAX);
                let _ = InvalidateRect(Some(window), None, false);
                let parent = WINDOW.get();
                if !parent.is_invalid() {
                    let _ = SetTimer(Some(parent), SETTINGS_CLOSE_TIMER, SETTINGS_CLOSE_MS, None);
                }
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                let point = client_point(lparam);
                if let Some(hit) = settings_hit_at(point.y) {
                    apply_settings_item(hit.item);
                }
                LRESULT(0)
            }
            WM_DESTROY => {
                let _ = KillTimer(Some(window), MONITORS_HOVER_TIMER);
                let _ = KillTimer(Some(window), LANGUAGES_HOVER_TIMER);
                if SETTINGS_HWND.get() == window {
                    SETTINGS_HWND.set(HWND(std::ptr::null_mut()));
                }
                close_monitors_panel();
                close_languages_panel();
                SETTINGS_HOVER.set(usize::MAX);
                SETTINGS_HITS.set(Vec::new());
                LRESULT(0)
            }
            WM_NCACTIVATE => crate::fluent::nc_activate(window, wparam, lparam),
            WM_ERASEBKGND => LRESULT(1),
            _ => DefWindowProcW(window, message, wparam, lparam),
        }
    }
}

/// Shared geometry for the monitors cascade: one horizontal row per display,
/// equal-width Left/Right/Off columns (shared X across every row).
struct MonitorPlaceGrid {
    row_h: i32,
    /// Equal width for Left / Right / Off (same for every row).
    cell_w: i32,
    /// Left edge of the Left / Right / Off columns.
    col_x: [i32; 3],
}

impl MonitorPlaceGrid {
    fn new(client_right: i32) -> Self {
        let row_h = s(ACTION);
        let label_col = s(PLACE_LABEL_MIN);
        let trailing = s(PLACE_RIGHT_PAD);
        let avail = (client_right - label_col - trailing).max(s(PLACE_CELL_W) * 3);
        // Identical integer widths for all three choice columns.
        let cell_w = avail / 3;
        let col0 = label_col;
        Self { row_h, cell_w, col_x: [col0, col0 + cell_w, col0 + cell_w * 2] }
    }

    fn row_top(&self, index: usize) -> i32 {
        menu_inset() + index as i32 * self.row_h
    }

    fn cell_rect(&self, row: usize, col: usize) -> RECT {
        let top = self.row_top(row);
        let left = self.col_x[col];
        RECT { left, top, right: left + self.cell_w, bottom: top + self.row_h }
    }
}

fn paint_monitors(window: HWND) {
    let Some(view) = VIEW.with(|v| v.borrow().clone()) else { return };
    paint_popup(window, |memory, client| {
        let hits = render_monitors(memory, client, &view);
        MONITOR_HITS.set(hits);
    });
}

fn render_monitors(memory: HDC, client: RECT, view: &View) -> Vec<SettingsHit> {
    let settings = &view.settings;
    unsafe {
        let bg = CreateSolidBrush(COLORREF(theme().bg));
        let _ = FillRect(memory, &client, bg);
        let _ = DeleteObject(bg.into());
        let body = ui_fonts::ui_regular(-s(13));
        SetBkMode(memory, TRANSPARENT);

        let grid = MonitorPlaceGrid::new(client.right);
        let mut hits = Vec::new();
        let hover = MONITOR_HOVER.get();
        let choices = [(DisplayPlacement::Left, tr("Left")), (DisplayPlacement::Right, tr("Right")), (DisplayPlacement::Off, tr("Off"))];

        if settings.monitors.is_empty() {
            let _ = SelectObject(memory, body.into());
            SetTextColor(memory, COLORREF(theme().icon_muted));
            let text = wide(&tr("All monitors"));
            let _ = TextOutW(memory, s(PAD), action_text_y(memory, menu_inset()), &text);
        }

        for (index, monitor) in settings.monitors.iter().enumerate() {
            let row_top = grid.row_top(index);
            let row_bottom = row_top + grid.row_h;

            let mut label = monitor.label.clone();
            if !monitor.connected {
                label.push_str(&format!(" ({})", tr("disconnected")));
            }
            let _ = SelectObject(memory, body.into());
            SetTextColor(memory, COLORREF(theme().text));
            let mut label_size = SIZE::default();
            let label_wide = wide(&label);
            let _ = GetTextExtentPoint32W(memory, &label_wide, &mut label_size);
            let label_y = ui_fonts::cap_centered_y(memory, row_top + grid.row_h / 2);
            let _ = TextOutW(memory, s(PAD), label_y, &label_wide);

            for (col, (place, cell_label)) in choices.iter().enumerate() {
                let rect = grid.cell_rect(index, col);
                let item = SettingsItem::MonitorPlace { index: index as u16, place: *place };
                let hit_index = hits.len();
                let active = monitor.placement == *place;
                // Paint every cell chrome so columns stay a visible aligned grid
                // (selected-only fills read as a diagonal staircase across rows).
                let fill = if hover == hit_index {
                    theme().hover
                } else if active {
                    theme().selected
                } else {
                    theme().cascade_bg
                };
                // Same inset and corners as the row highlights of the other menus.
                let inset = RECT { left: rect.left + s(2), top: rect.top + s(2), right: rect.right - s(2), bottom: rect.bottom - s(2) };
                if fill != theme().cascade_bg {
                    crate::fluent::fill_round(memory, inset, s(4), fill);
                }
                draw_place_cell(memory, body, &rect, cell_label, active);
                hits.push(SettingsHit { top: row_top, bottom: row_bottom, left: rect.left, right: rect.right, item });
            }
        }

        let _ = DeleteObject(body.into());
        hits
    }
}

fn fill_cell(hdc: HDC, left: i32, top: i32, right: i32, bottom: i32, color: u32) {
    unsafe {
        let brush = CreateSolidBrush(COLORREF(color));
        let rect = RECT { left, top, right, bottom };
        let _ = FillRect(hdc, &rect, brush);
        let _ = DeleteObject(brush.into());
    }
}

fn draw_place_cell(hdc: HDC, font: HFONT, cell: &RECT, label: &str, active: bool) {
    unsafe {
        let _ = SelectObject(hdc, font.into());
        let color = if active { crate::theme::chrome_accent() } else { COLORREF(theme().text_secondary) };
        SetTextColor(hdc, color);
        // Label and (when chosen) the check icon, centred together in the cell.
        let label_wide = wide(label);
        let mut label_size = SIZE::default();
        let _ = GetTextExtentPoint32W(hdc, &label_wide, &mut label_size);
        let check = s(12);
        let check_gap = s(PLACE_CHECK_GAP);
        let content_w = if active { label_size.cx + check_gap + check } else { label_size.cx };
        let cell_h = (cell.bottom - cell.top).max(0);
        let x = cell.left + ((cell.right - cell.left) - content_w).max(0) / 2;
        let _ = TextOutW(hdc, x, ui_fonts::cap_centered_y(hdc, cell.top + cell_h / 2), &label_wide);
        if active {
            icons::draw(hdc, Icon::Check, x + label_size.cx + check_gap, cell.top + (cell_h - check) / 2, check, color);
        }
    }
}

fn monitors_hit_at(x: i32, y: i32) -> Option<SettingsHit> {
    let hits = MONITOR_HITS.take();
    let hit = hits.iter().find(|hit| y >= hit.top && y < hit.bottom && (hit.right <= 0 || (x >= hit.left && x < hit.right))).cloned();
    MONITOR_HITS.set(hits);
    hit
}

fn update_monitors_hover(window: HWND, x: i32, y: i32) {
    let hits = MONITOR_HITS.take();
    let next = hits
        .iter()
        .position(|hit| y >= hit.top && y < hit.bottom && (hit.right <= 0 || (x >= hit.left && x < hit.right)))
        .unwrap_or(usize::MAX);
    MONITOR_HITS.set(hits);
    if MONITOR_HOVER.get() == next {
        return;
    }
    MONITOR_HOVER.set(next);
    unsafe {
        let _ = InvalidateRect(Some(window), None, false);
    }
}

unsafe extern "system" fn monitors_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match message {
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let _ = BeginPaint(window, &mut ps);
                paint_monitors(window);
                let _ = EndPaint(window, &ps);
                LRESULT(0)
            }
            WM_MOUSEMOVE => {
                let point = client_point(lparam);
                let mut track =
                    TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: window, dwHoverTime: 0 };
                let _ = TrackMouseEvent(&mut track);
                let parent = WINDOW.get();
                if !parent.is_invalid() {
                    let _ = KillTimer(Some(parent), SETTINGS_CLOSE_TIMER);
                }
                update_monitors_hover(window, point.x, point.y);
                LRESULT(0)
            }
            WM_MOUSELEAVE => {
                MONITOR_HOVER.set(usize::MAX);
                let _ = InvalidateRect(Some(window), None, false);
                let parent = WINDOW.get();
                if !parent.is_invalid() {
                    let _ = SetTimer(Some(parent), SETTINGS_CLOSE_TIMER, SETTINGS_CLOSE_MS, None);
                }
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                let point = client_point(lparam);
                if let Some(hit) = monitors_hit_at(point.x, point.y) {
                    apply_settings_item(hit.item);
                }
                LRESULT(0)
            }
            WM_DESTROY => {
                if MONITORS_HWND.get() == window {
                    MONITORS_HWND.set(HWND(std::ptr::null_mut()));
                }
                MONITOR_HOVER.set(usize::MAX);
                MONITOR_HITS.set(Vec::new());
                if !languages_is_open() {
                    SETTINGS_EXPANDED.set(false);
                }
                let settings = SETTINGS_HWND.get();
                if !settings.is_invalid() {
                    let _ = InvalidateRect(Some(settings), None, false);
                }
                LRESULT(0)
            }
            WM_NCACTIVATE => crate::fluent::nc_activate(window, wparam, lparam),
            WM_ERASEBKGND => LRESULT(1),
            _ => DefWindowProcW(window, message, wparam, lparam),
        }
    }
}

fn paint_languages(window: HWND) {
    let Some(view) = VIEW.with(|v| v.borrow().clone()) else { return };
    paint_popup(window, |memory, client| {
        let hits = render_languages(memory, client, &view);
        LANGUAGE_HITS.set(hits);
    });
}

fn render_languages(memory: HDC, client: RECT, view: &View) -> Vec<SettingsHit> {
    let selected = view.settings.language.clone();
    let choices = gearbar::i18n::language_menu_choices();
    unsafe {
        let bg = CreateSolidBrush(COLORREF(theme().bg));
        let _ = FillRect(memory, &client, bg);
        let _ = DeleteObject(bg.into());
        let body = ui_fonts::ui_regular(-s(13));
        SetBkMode(memory, TRANSPARENT);
        let mut hits = Vec::new();
        let hover = LANGUAGE_HOVER.get();
        for (index, (code, name)) in choices.into_iter().enumerate() {
            let y = menu_inset() + index as i32 * s(ACTION);
            let active = code.eq_ignore_ascii_case(selected.trim()) || (code == "auto" && gearbar::i18n::is_auto_choice(&selected));
            if hover == index {
                fill_hover(memory, y, s(ACTION), client.right);
            } else if active {
                fill_selected(memory, y, s(ACTION), client.right);
            }
            draw_settings_row(memory, body, y, &name, active, false, client.right);
            hits.push(SettingsHit {
                top: y,
                bottom: y + s(ACTION),
                left: 0,
                right: 0,
                item: SettingsItem::LanguagePick { index: index as u16 },
            });
        }
        let _ = DeleteObject(body.into());
        hits
    }
}

fn languages_hit_at(y: i32) -> Option<SettingsHit> {
    let hits = LANGUAGE_HITS.take();
    let hit = hits.iter().find(|hit| y >= hit.top && y < hit.bottom).cloned();
    LANGUAGE_HITS.set(hits);
    hit
}

fn update_languages_hover(window: HWND, y: i32) {
    let hits = LANGUAGE_HITS.take();
    let next = hits.iter().position(|hit| y >= hit.top && y < hit.bottom).unwrap_or(usize::MAX);
    LANGUAGE_HITS.set(hits);
    if LANGUAGE_HOVER.get() == next {
        return;
    }
    LANGUAGE_HOVER.set(next);
    unsafe {
        let _ = InvalidateRect(Some(window), None, false);
    }
}

unsafe extern "system" fn languages_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match message {
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let _ = BeginPaint(window, &mut ps);
                paint_languages(window);
                let _ = EndPaint(window, &ps);
                LRESULT(0)
            }
            WM_MOUSEMOVE => {
                let point = client_point(lparam);
                let mut track =
                    TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: window, dwHoverTime: 0 };
                let _ = TrackMouseEvent(&mut track);
                let parent = WINDOW.get();
                if !parent.is_invalid() {
                    let _ = KillTimer(Some(parent), SETTINGS_CLOSE_TIMER);
                }
                update_languages_hover(window, point.y);
                LRESULT(0)
            }
            WM_MOUSELEAVE => {
                LANGUAGE_HOVER.set(usize::MAX);
                let _ = InvalidateRect(Some(window), None, false);
                let parent = WINDOW.get();
                if !parent.is_invalid() {
                    let _ = SetTimer(Some(parent), SETTINGS_CLOSE_TIMER, SETTINGS_CLOSE_MS, None);
                }
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                let point = client_point(lparam);
                if let Some(hit) = languages_hit_at(point.y) {
                    apply_settings_item(hit.item);
                }
                LRESULT(0)
            }
            WM_DESTROY => {
                if LANGUAGES_HWND.get() == window {
                    LANGUAGES_HWND.set(HWND(std::ptr::null_mut()));
                }
                LANGUAGE_HOVER.set(usize::MAX);
                LANGUAGE_HITS.set(Vec::new());
                if !monitors_is_open() {
                    SETTINGS_EXPANDED.set(false);
                }
                let settings = SETTINGS_HWND.get();
                if !settings.is_invalid() {
                    let _ = InvalidateRect(Some(settings), None, false);
                }
                LRESULT(0)
            }
            WM_NCACTIVATE => crate::fluent::nc_activate(window, wparam, lparam),
            WM_ERASEBKGND => LRESULT(1),
            _ => DefWindowProcW(window, message, wparam, lparam),
        }
    }
}

unsafe extern "system" fn flyout_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match message {
            WM_PAINT => {
                #[cfg(test)]
                PAINTS.set(PAINTS.get() + 1);
                let mut ps = PAINTSTRUCT::default();
                let _ = BeginPaint(window, &mut ps);
                let view = if window == WINDOW.get() {
                    VIEW.with(|v| v.borrow().clone())
                } else {
                    CLOSING.with(|c| c.borrow().as_ref().filter(|(closing, _)| *closing == window).map(|(_, view)| view.clone()))
                };
                if let Some(view) = view {
                    paint(window, &view);
                }
                let _ = EndPaint(window, &ps);
                LRESULT(0)
            }
            WM_CTLCOLOREDIT => {
                let hdc = HDC(wparam.0 as *mut _);
                SetTextColor(hdc, COLORREF(theme().text));
                SetBkColor(hdc, COLORREF(theme().edit_bg));
                LRESULT(edit_brush().0 as isize)
            }
            WM_MOUSEWHEEL => {
                // The list scrolls when it does not fit; not under an open picker or rename box,
                // which sit on their rows.
                let editing = EDIT.with(|e| e.borrow().is_some());
                if !editing && !picker_open() && PICKER_ANIM.get().is_none() {
                    let mut client = RECT::default();
                    let _ = GetClientRect(window, &mut client);
                    let delta = ((wparam.0 >> 16) & 0xffff) as i16 as i32;
                    let next = (LIST_SCROLL.get() - delta * s(ROW) / 120).clamp(0, max_list_scroll(client.bottom));
                    if next != LIST_SCROLL.get() {
                        LIST_SCROLL.set(next);
                        crate::tooltip::hide();
                        let _ = InvalidateRect(Some(window), None, false);
                        let mut cursor = POINT::default();
                        let _ = GetCursorPos(&mut cursor);
                        let _ = ScreenToClient(window, &mut cursor);
                        update_hover(window, cursor);
                    }
                }
                LRESULT(0)
            }
            WM_EDIT_SAVE => {
                if picker_open() {
                    pick_first_found(window)
                } else {
                    save_edit()
                }
                LRESULT(0)
            }
            WM_EDIT_CANCEL => {
                if !close_picker(window) {
                    cancel_edit()
                }
                LRESULT(0)
            }
            WM_COMMAND if (wparam.0 & 0xffff) as isize == SEARCH_ID && ((wparam.0 >> 16) & 0xffff) as u32 == EN_CHANGE => {
                search_changed(window);
                LRESULT(0)
            }
            WM_TIMER if wparam.0 == OUTSIDE_TIMER => {
                close_if_clicked_outside();
                LRESULT(0)
            }
            WM_TIMER if wparam.0 == SETTINGS_HOVER_TIMER => {
                let _ = KillTimer(Some(window), SETTINGS_HOVER_TIMER);
                if SETTINGS_ARMED.get() {
                    open_settings_panel();
                }
                LRESULT(0)
            }
            WM_TIMER if wparam.0 == SETTINGS_CLOSE_TIMER => {
                let _ = KillTimer(Some(window), SETTINGS_CLOSE_TIMER);
                let mut cursor = POINT::default();
                let _ = GetCursorPos(&mut cursor);
                let on_settings_row = is_settings_row({
                    let mut client = cursor;
                    let _ = ScreenToClient(window, &mut client);
                    client
                });
                if !point_inside_ui(cursor)
                    || (!on_settings_row
                        && !point_in_hwnd(SETTINGS_HWND.get(), cursor)
                        && !point_in_hwnd(MONITORS_HWND.get(), cursor)
                        && !point_in_hwnd(LANGUAGES_HWND.get(), cursor))
                {
                    close_settings_panel();
                }
                LRESULT(0)
            }
            WM_MOUSEMOVE => {
                let point = client_point(lparam);
                let mut track =
                    TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: window, dwHoverTime: 0 };
                let _ = TrackMouseEvent(&mut track);
                if let Some(drag) = SLIDER_DRAG.with(|d| d.borrow().clone()) {
                    // The release can be lost to another window: the drag ends here then,
                    // where the slider was last.
                    if wparam.0 & 0x0001 != 0 {
                        // MK_LBUTTON
                        slide(window, point.x, &drag, false);
                    } else {
                        finish_slide();
                        let _ = InvalidateRect(Some(window), None, false);
                    }
                    crate::tooltip::hide();
                } else if ROW_DRAG.with(|d| d.borrow().is_some()) {
                    let _ = update_row_drag(window, point);
                    crate::tooltip::hide();
                } else {
                    update_hover(window, point);
                    track_tip(window, point);
                }
                LRESULT(0)
            }
            WM_MOUSELEAVE => {
                crate::tooltip::hide();
                if HOVER.get() != usize::MAX {
                    HOVER.set(usize::MAX);
                    let _ = InvalidateRect(Some(window), None, false);
                }
                if settings_is_open() {
                    let _ = SetTimer(Some(window), SETTINGS_CLOSE_TIMER, SETTINGS_CLOSE_MS, None);
                } else {
                    SETTINGS_ARMED.set(false);
                    let _ = KillTimer(Some(window), SETTINGS_HOVER_TIMER);
                }
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                let point = client_point(lparam);
                crate::tooltip::hide();
                if picker_open() {
                    // The icon picker handles its clicks on button-up.
                    LRESULT(0)
                } else if editing() {
                    // Save/cancel run on button-up only. Ending edit here would clear
                    // EDIT before WM_LBUTTONUP, and the same click would then hit the
                    // idle pencil/eye handlers (re-open rename / toggle visibility).
                    LRESULT(0)
                } else if let Some(row) = hit_row(point) {
                    if row.chrome.is_some() {
                        LRESULT(0)
                    } else {
                        let on_pencil = row.pencil.is_some_and(|r| point_in_rect(point, r));
                        let on_eye = row.eye.is_some_and(|r| point_in_rect(point, r));
                        let on_audio = row.audio.iter().any(|hit| point_in_rect(point, hit.rect))
                            || row.kind_icon.is_some_and(|r| point_in_rect(point, r))
                            || row.fold.is_some_and(|r| point_in_rect(point, r));
                        let option = row.options.iter().copied().find(|hit| point_in_rect(point, hit.rect()));
                        let slider = match (option, &row.light) {
                            (Some(OptionHit::Speed { left, right, .. }), _) => Some(SliderDrag::Speed(left, right)),
                            (Some(OptionHit::Brightness { left, right, .. }), Some(key)) => {
                                Some(SliderDrag::Brightness(key.clone(), left, right))
                            }
                            (Some(OptionHit::Hue { left, right, .. }), Some(key)) => Some(SliderDrag::Hue(key.clone(), left, right)),
                            _ => None,
                        };
                        if let Some(drag) = slider {
                            // The slider follows the pointer from the press on.
                            SLIDER_DRAG.with(|d| *d.borrow_mut() = Some(drag.clone()));
                            let _ = SetCapture(window);
                            slide(window, point.x, &drag, false);
                            LRESULT(0)
                        } else if let Some(key) = row.device_key.clone() {
                            if on_pencil || on_eye || on_audio || option.is_some() {
                                // Handled on button-up so click stays precise.
                                LRESULT(0)
                            } else {
                                begin_row_drag(key, point, row.top);
                                let _ = SetCapture(window);
                                LRESULT(0)
                            }
                        } else {
                            LRESULT(0)
                        }
                    }
                } else {
                    LRESULT(0)
                }
            }
            WM_RBUTTONUP => {
                // Capture routes outside right-clicks here; dismiss like left-click away
                // without touching an in-progress row reorder (left-button drag).
                let point = client_point(lparam);
                let mut client = RECT::default();
                let _ = GetClientRect(window, &mut client);
                if point.x < 0 || point.y < 0 || point.x >= client.right || point.y >= client.bottom {
                    if dragging_row() {
                        return LRESULT(0);
                    }
                    if !point_inside_ui({
                        let mut screen = point;
                        let _ = ClientToScreen(window, &mut screen);
                        screen
                    }) {
                        if editing() {
                            cancel_edit();
                        } else if !PINNED.get() {
                            close();
                        }
                    }
                }
                LRESULT(0)
            }
            WM_LBUTTONUP if SLIDER_DRAG.with(|d| d.borrow().is_some()) => {
                // Release: keep the value.
                if let Some(drag) = SLIDER_DRAG.take() {
                    slide(window, client_point(lparam).x, &drag, true);
                }
                LRESULT(0)
            }
            WM_LBUTTONUP if picker_open() => {
                // An icon or "Detect automatically" picks; elsewhere in the card nothing happens;
                // anywhere else (the device icon again too) closes the picker.
                let point = client_point(lparam);
                if let Some(hit) = pick_hit_at(point) {
                    pick_icon(window, hit.id);
                } else if !in_picker_card(point) {
                    close_picker(window);
                }
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                let point = client_point(lparam);
                let mut client = RECT::default();
                let _ = GetClientRect(window, &mut client);
                if point.x < 0 || point.y < 0 || point.x >= client.right || point.y >= client.bottom {
                    // Commit reorder even if the pointer is released slightly outside the card.
                    if ROW_DRAG.with(|d| d.borrow().as_ref().is_some_and(|drag| drag.active)) {
                        let _ = finish_row_drag(window);
                        LRESULT(0)
                    } else {
                        ROW_DRAG.with(|d| *d.borrow_mut() = None);
                        INSERT_Y.set(-1);
                        if !point_inside_ui({
                            let mut screen = point;
                            let _ = ClientToScreen(window, &mut screen);
                            screen
                        }) {
                            if editing() {
                                cancel_edit();
                            } else if !PINNED.get() {
                                close();
                            }
                        }
                        LRESULT(0)
                    }
                } else if let Some(ChromeHit::Close) = hit_row(point).and_then(|r| r.chrome) {
                    close();
                    LRESULT(0)
                } else if let Some(ChromeHit::FoldOffline) = hit_row(point).and_then(|r| r.chrome) {
                    toggle_offline(window);
                    LRESULT(0)
                } else if let Some(ChromeHit::FoldLights) = hit_row(point).and_then(|r| r.chrome) {
                    toggle_lights(window);
                    LRESULT(0)
                } else if let Some(ChromeHit::Pin) = hit_row(point).and_then(|r| r.chrome) {
                    PINNED.set(!PINNED.get());
                    let _ = InvalidateRect(Some(window), None, false);
                    LRESULT(0)
                } else if editing() {
                    // ✓ / ✗ (and click-away) while renaming — consume this up fully so
                    // idle pencil/eye dispatch below never sees the same click.
                    if let Some(row) = hit_row(point) {
                        let on_pencil = row.pencil.is_some_and(|r| point_in_rect(point, r));
                        let on_eye = row.eye.is_some_and(|r| point_in_rect(point, r));
                        let edit_hwnd = EDIT.with(|e| e.borrow().as_ref().map(|s| s.hwnd));
                        let on_edit = edit_hwnd.is_some_and(|hwnd| {
                            let mut rect = RECT::default();
                            GetClientRect(hwnd, &mut rect).is_ok() && {
                                let mut tl = POINT { x: rect.left, y: rect.top };
                                let mut br = POINT { x: rect.right, y: rect.bottom };
                                let _ = ClientToScreen(hwnd, &mut tl);
                                let _ = ClientToScreen(hwnd, &mut br);
                                let mut screen = point;
                                let _ = ClientToScreen(window, &mut screen);
                                screen.x >= tl.x && screen.x < br.x && screen.y >= tl.y && screen.y < br.y
                            }
                        });
                        if on_pencil {
                            save_edit();
                        } else if on_eye || !on_edit {
                            cancel_edit();
                        }
                    } else {
                        cancel_edit();
                    }
                    LRESULT(0)
                } else if dragging_row() {
                    match finish_row_drag(window) {
                        Some(click_key) => {
                            // Click without drag movement — open chart, unless eye/pencil.
                            if let Some(row) = hit_row(point) {
                                if row.pencil.is_some_and(|r| point_in_rect(point, r)) {
                                    let name = VIEW.with(|v| {
                                        v.borrow()
                                            .as_ref()
                                            .and_then(|view| view.readings.iter().find(|r| r.key == click_key))
                                            .map(|r| r.name.clone())
                                            .unwrap_or_default()
                                    });
                                    begin_edit(window, &click_key, &name, row.top);
                                    LRESULT(0)
                                } else if row.eye.is_some_and(|r| point_in_rect(point, r)) {
                                    emit(Action::ToggleVisibility(click_key));
                                    if !settings_is_open() && !cascade_is_open() {
                                        let _ = SetCapture(window);
                                    }
                                    LRESULT(0)
                                } else {
                                    let owner = GetWindow(window, GW_OWNER).unwrap_or(window);
                                    let devices = VIEW.with(|v| v.borrow().as_ref().map(|view| view.readings.clone()).unwrap_or_default());
                                    close();
                                    chart::open(owner, &click_key, &devices);
                                    LRESULT(0)
                                }
                            } else {
                                LRESULT(0)
                            }
                        }
                        None => {
                            // Active reorder committed — do not also fire footer actions under the cursor.
                            LRESULT(0)
                        }
                    }
                } else if ROW_DRAG.with(|d| d.borrow().is_none()) {
                    // No pending drag — handle footer / non-device rows.
                    if let Some((key, hit)) = audio_hit_at(point) {
                        click_audio(window, &key, hit);
                        LRESULT(0)
                    } else if let Some(key) = fold_hit_at(point) {
                        toggle_options(window, key);
                        LRESULT(0)
                    } else if let Some((key, hit)) = light_hit_at(point) {
                        click_light(window, &key, hit);
                        LRESULT(0)
                    } else if let Some(key) = light_header_at(point) {
                        toggle_options(window, key);
                        LRESULT(0)
                    } else if let (Some(OptionHit::Disconnect(_)), Some(key)) =
                        (option_hit_at(point), hit_row(point).and_then(|row| row.device_key))
                    {
                        disconnect_device(&key);
                        LRESULT(0)
                    } else if let (Some(OptionHit::Remove(_)), Some(key)) =
                        (option_hit_at(point), hit_row(point).and_then(|row| row.device_key))
                    {
                        remove_device(&key);
                        LRESULT(0)
                    } else if let Some(OptionHit::Precision(_)) = option_hit_at(point) {
                        let mut state = POINTER.get();
                        if gearbar::pointer::set_precision(!state.precision) {
                            state.precision = !state.precision;
                            POINTER.set(state);
                        }
                        let _ = InvalidateRect(Some(window), None, false);
                        LRESULT(0)
                    } else if let Some(key) =
                        hit_row(point).filter(|row| row.kind_icon.is_some_and(|r| point_in_rect(point, r))).and_then(|row| row.device_key)
                    {
                        open_picker(window, &key);
                        LRESULT(0)
                    } else if let Some(row) = hit_row(point) {
                        if row.pencil.is_some_and(|r| point_in_rect(point, r)) {
                            if let Some(key) = row.device_key.clone() {
                                let name = VIEW.with(|v| {
                                    v.borrow()
                                        .as_ref()
                                        .and_then(|view| view.readings.iter().find(|r| r.key == key))
                                        .map(|r| r.name.clone())
                                        .unwrap_or_default()
                                });
                                begin_edit(window, &key, &name, row.top);
                            }
                            LRESULT(0)
                        } else if row.eye.is_some_and(|eye| point_in_rect(point, eye)) {
                            if let Some(key) = row.device_key {
                                emit(Action::ToggleVisibility(key));
                                if !settings_is_open() && !cascade_is_open() {
                                    let _ = SetCapture(window);
                                }
                            }
                            LRESULT(0)
                        } else if row.action.is_none() && is_settings_row(point) {
                            SETTINGS_ARMED.set(true);
                            open_settings_panel();
                            LRESULT(0)
                        } else if let Some(action) = row.action {
                            let keep_open = matches!(
                                action,
                                Action::Refresh
                                    | Action::CycleLowBattery
                                    | Action::ToggleStartup
                                    | Action::ToggleLight
                                    | Action::ToggleOffline
                                    | Action::ToggleWidget
                                    | Action::SetMonitorPlacement { .. }
                                    | Action::SetLanguage { .. }
                                    | Action::ToggleVisibility(_)
                                    | Action::RenameDevice { .. }
                                    | Action::Reorder(_)
                            );
                            emit(action);
                            if keep_open {
                                if !settings_is_open() && !cascade_is_open() {
                                    let _ = SetCapture(window);
                                }
                            } else {
                                close();
                            }
                            LRESULT(0)
                        } else {
                            LRESULT(0)
                        }
                    } else {
                        LRESULT(0)
                    }
                } else {
                    LRESULT(0)
                }
            }
            WM_KEYDOWN if wparam.0 == VK_ESCAPE.0 as usize => {
                if editing() {
                    cancel_edit();
                } else if close_picker(window) {
                } else if settings_is_open() {
                    close_settings_panel();
                } else {
                    close();
                }
                LRESULT(0)
            }
            WM_ACTIVATE if wparam.0 as u32 & 0xffff == WA_INACTIVE => {
                if editing() || picker_open() {
                    // Keep flyout open while the child EDIT holds focus transitions.
                } else if PINNED.get() {
                    // Pinned flyout stays open on outside focus loss.
                } else if !modal_keep_open() && !settings_is_open() {
                    close();
                }
                LRESULT(0)
            }
            WM_DESTROY => {
                destroy_edit(false);
                destroy_picker();
                ROW_DRAG.with(|d| *d.borrow_mut() = None);
                INSERT_Y.set(-1);
                let _ = KillTimer(Some(window), OUTSIDE_TIMER);
                let _ = KillTimer(Some(window), SETTINGS_HOVER_TIMER);
                let _ = KillTimer(Some(window), SETTINGS_CLOSE_TIMER);
                if GetCapture() == window {
                    let _ = ReleaseCapture();
                }
                destroy_tip();
                close_settings_panel();
                WINDOW.set(HWND(std::ptr::null_mut()));
                HOVER.set(usize::MAX);
                ACTION_TX.set(None);
                VIEW.with(|view| *view.borrow_mut() = None);
                LRESULT(0)
            }
            WM_NCACTIVATE => crate::fluent::nc_activate(window, wparam, lparam),
            WM_ERASEBKGND => LRESULT(1),
            _ => DefWindowProcW(window, message, wparam, lparam),
        }
    }
}

/// Cursor point, or (0,0) if unavailable — used so setup UI lands on the active monitor.
fn setup_anchor_point() -> POINT {
    let mut cursor = POINT::default();
    unsafe {
        if GetCursorPos(&mut cursor).is_ok() {
            return cursor;
        }
    }
    POINT { x: 0, y: 0 }
}

/// Center a `width`×`height` window in the work area of the monitor under the cursor.
fn center_on_cursor_monitor(width: i32, height: i32) -> (i32, i32) {
    let area = work_area_at(setup_anchor_point());
    let margin = 8;
    let x = ((area.left + area.right) - width) / 2;
    let y = ((area.top + area.bottom) - height) / 2;
    let max_x = (area.right - margin - width).max(area.left + margin);
    let max_y = (area.bottom - margin - height).max(area.top + margin);
    (x.clamp(area.left + margin, max_x), y.clamp(area.top + margin, max_y))
}

fn dpi_at_cursor() -> i32 {
    dpi::effective_at_point(setup_anchor_point())
}

/// Tiny host on the cursor's monitor (legacy owner for setup modal EnableWindow).
fn setup_message_host() -> Option<HWND> {
    unsafe {
        let (x, y) = center_on_cursor_monitor(8, 8);
        let instance = GetModuleHandleW(None).ok();
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            w!("STATIC"),
            None,
            WS_POPUP,
            x,
            y,
            8,
            8,
            None,
            None,
            instance.map(|h| h.into()),
            None,
        )
        .ok()
    }
}

fn destroy_setup_host(host: Option<HWND>) {
    if let Some(hwnd) = host.filter(|h| !h.is_invalid()) {
        unsafe {
            if IsWindow(Some(hwnd)).as_bool() {
                let _ = DestroyWindow(hwnd);
            }
        }
    }
}

/// Guided setup: intro → unplug → plug → listen → exact percent 1–100 → save profile.
pub fn run_setup_wizard(_owner: HWND) -> Option<String> {
    // Close the flyout first so it doesn't steal focus from the guided dialogs.
    close();
    let host = setup_message_host();
    let owner = host.unwrap_or_default();
    let result = (|| {
        if !setup_ask_ok(
            owner,
            &tr(
                "This guided setup finds a battery report for an unsupported device.\n\nMake sure the device is connected now.\n\nClick OK to continue.",
            ),
        ) {
            return None;
        }
        if !setup_ask_ok(owner, &tr("Unplug the device (or remove the dongle).\n\nWhen it is unplugged, click OK.")) {
            return None;
        }
        if !setup_ask_ok(owner, &tr("Plug the device or dongle back in.\n\nWhen it is connected, click OK.")) {
            return None;
        }

        let frames = capture_with_progress(owner);
        if frames.is_empty() {
            setup_info(owner, &tr("No device signal was found.\nTry again with the device powered and the dongle plugged in."));
            return None;
        }

        // Pick the strongest candidate quietly — never show raw HID/hex to the user.
        let pick = frames.first()?.clone();
        let percent = prompt_percent(owner)?;
        let suggestions = setup::suggest_offsets(&pick, percent);
        let (offset, scale) = suggestions.first().copied().unwrap_or((pick.bytes.len().saturating_sub(1).min(6), 1.0));
        let name = format!("{:04X}:{:04X}", pick.vid, pick.pid);
        let profile = setup::profile_from_frame(&pick, &name, offset, scale);
        if setup::upsert_profile(profile.clone()) { Some(format!("{} · {}%", tr("Device added"), percent)) } else { None }
    })();
    destroy_setup_host(host);
    result
}

/// Dark flyout-styled OK/Cancel dialog. Returns true when OK is chosen.
pub fn show_confirm_dialog(message: &str) -> bool {
    themed_dialog(message, DialogButtons::OkCancel)
}

fn setup_ask_ok(_owner: HWND, message: &str) -> bool {
    themed_dialog(message, DialogButtons::OkCancel)
}

fn setup_info(_owner: HWND, message: &str) {
    let _ = themed_dialog(message, DialogButtons::Ok);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DialogButtons {
    Ok,
    OkCancel,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DialogHover {
    None,
    Primary,
    Secondary,
    Close,
}

#[derive(Clone)]
struct ThemedDialogState {
    message: String,
    buttons: DialogButtons,
    hover: DialogHover,
    primary: RECT,
    secondary: RECT,
    close: RECT,
    accepted: bool,
    done: bool,
}

thread_local! {
    static THEMED: RefCell<Option<ThemedDialogState>> = const { RefCell::new(None) };
    static PROGRESS_LABEL: RefCell<String> = const { RefCell::new(String::new()) };
    static PROGRESS_ELAPSED: Cell<u32> = const { Cell::new(0) };
    static PROGRESS_TOTAL: Cell<u32> = const { Cell::new(1) };
    static PERCENT_HOVER: Cell<u8> = const { Cell::new(0) };
    static PERCENT_OK_R: Cell<RECT> = const { Cell::new(RECT { left: 0, top: 0, right: 0, bottom: 0 }) };
    static PERCENT_CANCEL_R: Cell<RECT> = const { Cell::new(RECT { left: 0, top: 0, right: 0, bottom: 0 }) };
    static PERCENT_CLOSE_R: Cell<RECT> = const { Cell::new(RECT { left: 0, top: 0, right: 0, bottom: 0 }) };
}

fn empty_rect() -> RECT {
    RECT { left: 0, top: 0, right: 0, bottom: 0 }
}

fn dialog_face_font(size: i32, weight: i32) -> HFONT {
    ui_fonts::ui(-size, weight)
}

fn text_metrics_height(hdc: HDC) -> i32 {
    unsafe {
        let mut tm = TEXTMETRICW::default();
        if GetTextMetricsW(hdc, &mut tm).as_bool() { tm.tmHeight.max(1) } else { s(14) }
    }
}

fn auto_line_height(hdc: HDC) -> i32 {
    let h = text_metrics_height(hdc);
    (h * 135 + 50) / 100
}

fn wrap_lines(hdc: HDC, text: &str, max_w: i32) -> Vec<String> {
    let mut out = Vec::new();
    for paragraph in text.split('\n') {
        if paragraph.is_empty() {
            out.push(String::new());
            continue;
        }
        let words: Vec<&str> = paragraph.split_whitespace().collect();
        if words.is_empty() {
            out.push(String::new());
            continue;
        }
        let mut line = String::new();
        for word in words {
            let candidate = if line.is_empty() { word.to_owned() } else { format!("{line} {word}") };
            if measure_text(hdc, &candidate) <= max_w || line.is_empty() {
                line = candidate;
            } else {
                out.push(line);
                line = word.to_owned();
            }
        }
        if !line.is_empty() {
            out.push(line);
        }
    }
    out
}

fn measure_wrapped(hdc: HDC, text: &str, max_w: i32) -> i32 {
    let lines = wrap_lines(hdc, text, max_w);
    if lines.is_empty() {
        return 0;
    }
    let lh = auto_line_height(hdc);
    let para_gap = lh / 4;
    let mut h = 0;
    for (i, line) in lines.iter().enumerate() {
        if i > 0 && line.is_empty() {
            h += para_gap;
        }
        h += lh;
    }
    h
}

fn draw_wrapped(hdc: HDC, text: &str, rc: RECT) {
    unsafe {
        let max_w = (rc.right - rc.left).max(1);
        let lines = wrap_lines(hdc, text, max_w);
        let lh = auto_line_height(hdc);
        let para_gap = lh / 4;
        let mut y = rc.top;
        for (i, line) in lines.iter().enumerate() {
            if i > 0 && line.is_empty() {
                y += para_gap;
                continue;
            }
            if y + lh > rc.bottom {
                break;
            }
            if !line.is_empty() {
                let w = wide(line);
                let _ = TextOutW(hdc, rc.left, y, &w);
            }
            y += lh;
        }
    }
}

fn fill_round_rect(hdc: HDC, rc: RECT, radius: i32, fill: COLORREF, border: COLORREF) {
    unsafe {
        let brush = CreateSolidBrush(fill);
        let pen = CreatePen(PS_SOLID, 1, border);
        let old_brush = SelectObject(hdc, brush.into());
        let old_pen = SelectObject(hdc, pen.into());
        let _ = RoundRect(hdc, rc.left, rc.top, rc.right, rc.bottom, radius, radius);
        let _ = SelectObject(hdc, old_brush);
        let _ = SelectObject(hdc, old_pen);
        let _ = DeleteObject(brush.into());
        let _ = DeleteObject(pen.into());
    }
}

fn draw_mint_button(hdc: HDC, font: HFONT, rc: RECT, label: &str, primary: bool, hovered: bool) {
    unsafe {
        let radius = s(10).max(2);
        let (fill, border, text_color) = if primary {
            let mint = colorref(MINT);
            let fill = if hovered { colorref([0x88, 0xE8, 0xBB]) } else { mint };
            (fill, fill, COLORREF(0x00_12_12_12))
        } else {
            let fill = if hovered { COLORREF(theme().hover) } else { COLORREF(theme().button) };
            (fill, COLORREF(theme().border), COLORREF(theme().icon_muted))
        };
        fill_round_rect(hdc, rc, radius, fill, border);
        let _ = SelectObject(hdc, font.into());
        SetTextColor(hdc, text_color);
        SetBkMode(hdc, TRANSPARENT);
        let text = wide(label);
        let mut size = SIZE::default();
        let _ = GetTextExtentPoint32W(hdc, &text, &mut size);
        let x = rc.left + ((rc.right - rc.left) - size.cx) / 2;
        let y = ui_fonts::cap_centered_y(hdc, (rc.top + rc.bottom) / 2);
        let _ = TextOutW(hdc, x, y, &text);
    }
}

fn draw_dialog_chrome(
    hdc: HDC,
    client: RECT,
    title_font: HFONT,
    body_font: HFONT,
    _icons: HFONT,
    message: &str,
    buttons: DialogButtons,
    hover: DialogHover,
) -> (RECT, RECT, RECT) {
    unsafe {
        let bg = CreateSolidBrush(COLORREF(theme().bg));
        let _ = FillRect(hdc, &client, bg);
        let _ = DeleteObject(bg.into());
        SetBkMode(hdc, TRANSPARENT);

        let header_h = s(HEADER);

        // The brand icon is as big as the device icons below and fills their column; the title
        // stands in the text column.
        let brand = s(DEVICE_ICON);
        crate::app_icon::draw(hdc, s(PAD) + (s(DEVICE_ICON) - brand) / 2, (header_h - brand) / 2, brand);
        let _ = SelectObject(hdc, title_font.into());
        SetTextColor(hdc, COLORREF(theme().text));
        let title = wide("GearBar");
        let _ = TextOutW(hdc, text_column(), ui_fonts::cap_centered_y(hdc, header_h / 2), &title);

        let btn = s(28);
        let close = RECT {
            left: client.right - s(PAD) - btn,
            top: (header_h - btn) / 2,
            right: client.right - s(PAD),
            bottom: (header_h - btn) / 2 + btn,
        };
        let close_color = if hover == DialogHover::Close { colorref(CORAL) } else { COLORREF(theme().icon_muted) };
        icons::draw(hdc, Icon::Close, close.left + (btn - s(16)) / 2, close.top + (btn - s(16)) / 2, s(16), close_color);

        let msg_left = s(PAD);
        let msg_top = header_h + s(PAD);
        let msg_right = client.right - s(PAD);
        let msg_bottom = client.bottom - s(PAD) - s(DIALOG_BTN_H) - s(PAD);
        let _ = SelectObject(hdc, body_font.into());
        SetTextColor(hdc, COLORREF(theme().icon));
        draw_wrapped(hdc, message, RECT { left: msg_left, top: msg_top, right: msg_right, bottom: msg_bottom });

        let btn_w = s(DIALOG_BTN_W);
        let btn_h = s(DIALOG_BTN_H);
        let btn_y = client.bottom - s(PAD) - btn_h;
        let primary = RECT { left: client.right - s(PAD) - btn_w, top: btn_y, right: client.right - s(PAD), bottom: btn_y + btn_h };
        let secondary = if buttons == DialogButtons::OkCancel {
            RECT { left: primary.left - s(8) - btn_w, top: btn_y, right: primary.left - s(8), bottom: btn_y + btn_h }
        } else {
            empty_rect()
        };

        draw_mint_button(hdc, body_font, primary, "OK", true, hover == DialogHover::Primary);
        if buttons == DialogButtons::OkCancel {
            draw_mint_button(hdc, body_font, secondary, &tr("Cancel"), false, hover == DialogHover::Secondary);
        }

        // No perimeter stroke — CS_DROPSHADOW / DWM lift the dialog.

        (primary, secondary, close)
    }
}

fn paint_themed_dialog(window: HWND) {
    let Some(state) = THEMED.with(|t| t.borrow().clone()) else { return };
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
        let title = dialog_face_font(s(15), FW_SEMIBOLD.0 as i32);
        let body = dialog_face_font(s(14), FW_NORMAL.0 as i32);
        let icons = icon_font(s(16));
        let (primary, secondary, close) =
            draw_dialog_chrome(memory, client, title, body, icons, &state.message, state.buttons, state.hover);
        THEMED.with(|t| {
            if let Some(st) = t.borrow_mut().as_mut() {
                st.primary = primary;
                st.secondary = secondary;
                st.close = close;
            }
        });
        crate::fluent::present(window, hdc, memory, bits, client.right, client.bottom);
        let _ = SelectObject(memory, previous);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteObject(title.into());
        let _ = DeleteObject(body.into());
        let _ = DeleteObject(icons.into());
        let _ = DeleteDC(memory);
        let _ = ReleaseDC(Some(window), hdc);
    }
}

fn themed_dialog_hit(point: POINT) -> DialogHover {
    THEMED.with(|t| {
        let slot = t.borrow();
        let Some(st) = slot.as_ref() else { return DialogHover::None };
        if point_in_rect(point, st.close) {
            DialogHover::Close
        } else if point_in_rect(point, st.primary) {
            DialogHover::Primary
        } else if st.buttons == DialogButtons::OkCancel && point_in_rect(point, st.secondary) {
            DialogHover::Secondary
        } else {
            DialogHover::None
        }
    })
}

fn finish_themed_dialog(window: HWND, accepted: bool) {
    THEMED.with(|t| {
        if let Some(st) = t.borrow_mut().as_mut() {
            st.accepted = accepted;
            st.done = true;
        }
    });
    close_dialog(window);
}

fn themed_dialog(message: &str, buttons: DialogButtons) -> bool {
    unsafe {
        let prev_dpi = DPI.replace(dpi_at_cursor());
        THEMED.with(|t| {
            *t.borrow_mut() = Some(ThemedDialogState {
                message: message.to_owned(),
                buttons,
                hover: DialogHover::None,
                primary: empty_rect(),
                secondary: empty_rect(),
                close: empty_rect(),
                accepted: false,
                done: false,
            });
        });

        let instance = GetModuleHandleW(None).ok();
        let bg = CreateSolidBrush(COLORREF(theme().bg));
        let brand = crate::app_icon::load();
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS | CS_DROPSHADOW,
            lpfnWndProc: Some(themed_dialog_proc),
            hInstance: instance.map(|h| h.into()).unwrap_or_default(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hIcon: brand,
            hIconSm: brand,
            hbrBackground: bg,
            lpszClassName: SETUP_DIALOG_CLASS,
            ..Default::default()
        };
        let _ = RegisterClassExW(&class);

        let body = dialog_face_font(s(14), FW_NORMAL.0 as i32);
        let hdc = GetDC(None);
        let _ = SelectObject(hdc, body.into());
        let width = s(420);
        let text_w = width - s(PAD) * 2;
        let text_h = measure_wrapped(hdc, message, text_w).max(s(48));
        let _ = ReleaseDC(None, hdc);
        let _ = DeleteObject(body.into());
        let height = s(HEADER) + s(PAD) + text_h + s(PAD) + s(DIALOG_BTN_H) + s(PAD);
        let (x, y) = center_on_cursor_monitor(width, height);

        let Ok(window) = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            SETUP_DIALOG_CLASS,
            None,
            WS_POPUP,
            x,
            y,
            width,
            height,
            None,
            None,
            instance.map(|h| h.into()),
            None,
        ) else {
            DPI.set(prev_dpi);
            THEMED.with(|t| *t.borrow_mut() = None);
            return false;
        };
        apply_round_corners(window, width, height);
        crate::fluent::prepare_popup(window);
        crate::anim::fade_in(window, 0, s(crate::anim::WINDOW_RISE));
        let _ = SetWindowPos(window, Some(HWND_TOPMOST), x, y, width, height, SWP_SHOWWINDOW);
        let _ = SetForegroundWindow(window);
        let _ = InvalidateRect(Some(window), None, false);

        let mut message_msg = MSG::default();
        while THEMED.with(|t| t.borrow().as_ref().is_some_and(|st| !st.done)) {
            if GetMessageW(&mut message_msg, None, 0, 0).0 <= 0 {
                // The program ends: that is for the main loop to know too.
                PostQuitMessage(0);
                break;
            }
            let _ = TranslateMessage(&message_msg);
            DispatchMessageW(&message_msg);
            if !IsWindow(Some(window)).as_bool() {
                break;
            }
        }

        if IsWindow(Some(window)).as_bool() {
            close_dialog(window);
        }
        let accepted = THEMED.with(|t| t.borrow().as_ref().is_some_and(|st| st.accepted));
        THEMED.with(|t| *t.borrow_mut() = None);
        DPI.set(prev_dpi);
        accepted
    }
}

unsafe extern "system" fn themed_dialog_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match message {
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let _ = BeginPaint(window, &mut ps);
                paint_themed_dialog(window);
                let _ = EndPaint(window, &ps);
                LRESULT(0)
            }
            WM_NCACTIVATE => crate::fluent::nc_activate(window, wparam, lparam),
            WM_MOUSEMOVE => {
                let point = client_point(lparam);
                let hit = themed_dialog_hit(point);
                let changed = THEMED.with(|t| {
                    if let Some(st) = t.borrow_mut().as_mut()
                        && st.hover != hit
                    {
                        st.hover = hit;
                        return true;
                    }
                    false
                });
                if changed {
                    let _ = InvalidateRect(Some(window), None, false);
                }
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                let point = client_point(lparam);
                let close = THEMED.with(|t| t.borrow().as_ref().map(|st| st.close).unwrap_or_else(empty_rect));
                if point_in_header(point) && !point_in_rect(point, close) {
                    begin_caption_drag(window);
                }
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                match themed_dialog_hit(client_point(lparam)) {
                    DialogHover::Primary => finish_themed_dialog(window, true),
                    DialogHover::Secondary | DialogHover::Close => finish_themed_dialog(window, false),
                    DialogHover::None => {}
                }
                LRESULT(0)
            }
            // Not a key still held from the dialog before this one (bit 30: it was down already).
            WM_KEYDOWN if wparam.0 == VK_RETURN.0 as usize && lparam.0 & (1 << 30) == 0 => {
                finish_themed_dialog(window, true);
                LRESULT(0)
            }
            WM_KEYDOWN if wparam.0 == VK_ESCAPE.0 as usize => {
                let cancelable = THEMED.with(|t| t.borrow().as_ref().is_some_and(|st| st.buttons == DialogButtons::OkCancel));
                finish_themed_dialog(window, !cancelable);
                LRESULT(0)
            }
            WM_CLOSE => {
                finish_themed_dialog(window, false);
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            _ => DefWindowProcW(window, message, wparam, lparam),
        }
    }
}

fn capture_with_progress(owner: HWND) -> Vec<setup::CapturedFrame> {
    use std::sync::{Arc, Mutex};

    unsafe {
        let prev_dpi = DPI.replace(dpi_at_cursor());
        let instance = GetModuleHandleW(None).ok();
        let bg = CreateSolidBrush(COLORREF(theme().bg));
        let brand = crate::app_icon::load();
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW | CS_DROPSHADOW,
            lpfnWndProc: Some(setup_progress_proc),
            hInstance: instance.map(|h| h.into()).unwrap_or_default(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hIcon: brand,
            hIconSm: brand,
            hbrBackground: bg,
            lpszClassName: SETUP_PROGRESS_CLASS,
            ..Default::default()
        };
        let _ = RegisterClassExW(&class);

        let total = setup::CAPTURE_SECS as u32;
        PROGRESS_TOTAL.set(total.max(1));
        PROGRESS_ELAPSED.set(0);
        PROGRESS_LABEL.with(|t| {
            *t.borrow_mut() =
                trf("Listening for battery reports... {elapsed}/{total} s", &[("elapsed", "0"), ("total", &total.to_string())]);
        });

        let width = s(420);
        let height = s(HEADER) + s(96);
        let (x, y) = center_on_cursor_monitor(width, height);
        let Ok(window) = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            SETUP_PROGRESS_CLASS,
            None,
            WS_POPUP,
            x,
            y,
            width,
            height,
            None,
            None,
            instance.map(|h| h.into()),
            None,
        ) else {
            DPI.set(prev_dpi);
            return setup::capture(None);
        };
        apply_round_corners(window, width, height);
        crate::fluent::prepare_popup(window);
        crate::anim::fade_in(window, 0, s(crate::anim::WINDOW_RISE));
        let _ = SetWindowPos(window, Some(HWND_TOPMOST), x, y, width, height, SWP_SHOWWINDOW);
        let _ = SetForegroundWindow(window);
        let _ = EnableWindow(owner, false);

        let frames_slot: Arc<Mutex<Option<Vec<setup::CapturedFrame>>>> = Arc::new(Mutex::new(None));
        let frames_worker = Arc::clone(&frames_slot);
        let progress_hwnd = window.0 as usize;
        std::thread::spawn(move || {
            let hwnd = HWND(progress_hwnd as *mut _);
            let frames = setup::capture(Some(&|elapsed| {
                let _ = PostMessageW(Some(hwnd), WM_SETUP_PROGRESS, WPARAM(elapsed as usize), LPARAM(0));
            }));
            if let Ok(mut slot) = frames_worker.lock() {
                *slot = Some(frames);
            }
            let _ = PostMessageW(Some(hwnd), WM_SETUP_DONE, WPARAM(0), LPARAM(0));
        });

        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            if message.message == WM_SETUP_DONE {
                break;
            }
            if message.message == WM_SETUP_PROGRESS {
                let elapsed = message.wParam.0 as u32;
                PROGRESS_ELAPSED.set(elapsed);
                PROGRESS_LABEL.with(|t| {
                    *t.borrow_mut() = trf(
                        "Listening for battery reports... {elapsed}/{total} s",
                        &[("elapsed", &elapsed.to_string()), ("total", &total.to_string())],
                    );
                });
                let _ = InvalidateRect(Some(window), None, false);
                continue;
            }
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
            if !IsWindow(Some(window)).as_bool() {
                break;
            }
        }

        let _ = EnableWindow(owner, true);
        let _ = SetForegroundWindow(owner);
        if IsWindow(Some(window)).as_bool() {
            close_dialog(window);
        }
        DPI.set(prev_dpi);
        frames_slot.lock().ok().and_then(|mut g| g.take()).unwrap_or_default()
    }
}

fn paint_setup_progress(window: HWND) {
    let label = PROGRESS_LABEL.with(|t| t.borrow().clone());
    let elapsed = PROGRESS_ELAPSED.get();
    let total = PROGRESS_TOTAL.get().max(1);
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
        SetBkMode(memory, TRANSPARENT);

        let title = dialog_face_font(s(15), FW_SEMIBOLD.0 as i32);
        let body = dialog_face_font(s(14), FW_NORMAL.0 as i32);
        let icons = icon_font(s(16));
        let header_h = s(HEADER);
        let brand = s(DEVICE_ICON);
        crate::app_icon::draw(memory, s(PAD) + (s(DEVICE_ICON) - brand) / 2, (header_h - brand) / 2, brand);
        let _ = SelectObject(memory, title.into());
        SetTextColor(memory, COLORREF(theme().text));
        let heading = wide("GearBar");
        let _ = TextOutW(memory, text_column(), ui_fonts::cap_centered_y(memory, header_h / 2), &heading);

        let _ = SelectObject(memory, body.into());
        SetTextColor(memory, COLORREF(theme().icon));
        let text = wide(&label);
        let _ = TextOutW(memory, s(PAD), header_h + s(18), &text);

        let bar = RECT { left: s(PAD), top: header_h + s(48), right: client.right - s(PAD), bottom: header_h + s(48) + s(8) };
        fill_round_rect(memory, bar, s(8), COLORREF(theme().edit_bg), COLORREF(theme().border));
        let fill_w = ((bar.right - bar.left) as i64 * elapsed as i64 / total as i64) as i32;
        if fill_w > 0 {
            let filled = RECT { left: bar.left, top: bar.top, right: (bar.left + fill_w).min(bar.right), bottom: bar.bottom };
            fill_round_rect(memory, filled, s(8), colorref(MINT), colorref(MINT));
        }

        crate::fluent::present(window, hdc, memory, bits, client.right, client.bottom);
        let _ = SelectObject(memory, previous);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteObject(title.into());
        let _ = DeleteObject(body.into());
        let _ = DeleteObject(icons.into());
        let _ = DeleteDC(memory);
        let _ = ReleaseDC(Some(window), hdc);
    }
}

unsafe extern "system" fn setup_progress_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match message {
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let _ = BeginPaint(window, &mut ps);
                paint_setup_progress(window);
                let _ = EndPaint(window, &ps);
                LRESULT(0)
            }
            WM_NCACTIVATE => crate::fluent::nc_activate(window, wparam, lparam),
            WM_LBUTTONDOWN => {
                if point_in_header(client_point(lparam)) {
                    begin_caption_drag(window);
                }
                LRESULT(0)
            }
            WM_CLOSE => LRESULT(0), // ignore while listening
            WM_ERASEBKGND => LRESULT(1),
            WM_SETUP_PROGRESS | WM_SETUP_DONE => LRESULT(0),
            _ => DefWindowProcW(window, message, wparam, lparam),
        }
    }
}

thread_local! {
    static PERCENT_RESULT: Cell<Option<i32>> = const { Cell::new(None) };
    static PERCENT_EDIT: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
    static PERCENT_DONE: Cell<bool> = const { Cell::new(false) };
}

fn prompt_percent(owner: HWND) -> Option<i32> {
    loop {
        match prompt_percent_once(owner) {
            PromptOutcome::Ok(value) => return Some(value),
            PromptOutcome::Cancel => return None,
            PromptOutcome::Invalid => {
                setup_info(owner, &tr("Enter a whole number from 1 to 100."));
            }
        }
    }
}

enum PromptOutcome {
    Ok(i32),
    Cancel,
    Invalid,
}

fn prompt_percent_once(_owner: HWND) -> PromptOutcome {
    unsafe {
        PERCENT_RESULT.set(None);
        PERCENT_DONE.set(false);
        PERCENT_HOVER.set(0);
        let prev_dpi = DPI.replace(dpi_at_cursor());
        let instance = GetModuleHandleW(None).ok();
        let bg = CreateSolidBrush(COLORREF(theme().bg));
        let brand = crate::app_icon::load();
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW | CS_DROPSHADOW,
            lpfnWndProc: Some(setup_percent_proc),
            hInstance: instance.map(|h| h.into()).unwrap_or_default(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hIcon: brand,
            hIconSm: brand,
            hbrBackground: bg,
            lpszClassName: SETUP_PERCENT_CLASS,
            ..Default::default()
        };
        let _ = RegisterClassExW(&class);

        let width = s(420);
        let height = s(HEADER) + s(188);
        let (x, y) = center_on_cursor_monitor(width, height);
        let Ok(window) = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            SETUP_PERCENT_CLASS,
            None,
            WS_POPUP,
            x,
            y,
            width,
            height,
            None,
            None,
            instance.map(|h| h.into()),
            None,
        ) else {
            DPI.set(prev_dpi);
            return PromptOutcome::Cancel;
        };
        apply_round_corners(window, width, height);
        crate::anim::fade_in(window, 0, s(crate::anim::WINDOW_RISE));
        let _ = SetWindowPos(window, Some(HWND_TOPMOST), x, y, width, height, SWP_SHOWWINDOW);
        let _ = SetForegroundWindow(window);

        let edit_w = s(84);
        let edit_h = s(34);
        // Center the input row (edit + % + label) in the dialog.
        let unit_w = s(140);
        let row_w = edit_w + s(12) + unit_w;
        let edit_x = ((width - row_w) / 2).max(s(PAD));
        let edit_y = s(HEADER) + s(88);
        let edit_style = WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | ES_NUMBER as u32 | ES_CENTER as u32);
        let Ok(edit) = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            WC_EDITW,
            w!("50"),
            edit_style,
            edit_x,
            edit_y,
            edit_w,
            edit_h,
            Some(window),
            Some(HMENU(SETUP_EDIT_ID as *mut _)),
            instance.map(|h| h.into()),
            None,
        ) else {
            let _ = DestroyWindow(window);
            DPI.set(prev_dpi);
            return PromptOutcome::Cancel;
        };
        let font = dialog_face_font(s(16), FW_SEMIBOLD.0 as i32);
        SendMessageW(edit, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));
        PERCENT_EDIT.set(edit);
        SendMessageW(edit, EM_SETLIMITTEXT, Some(WPARAM(3)), Some(LPARAM(0)));

        let btn_w = s(DIALOG_BTN_W);
        let btn_h = s(DIALOG_BTN_H);
        let btn_y = height - s(PAD) - btn_h;
        PERCENT_OK_R.set(RECT { left: width - s(PAD) - btn_w, top: btn_y, right: width - s(PAD), bottom: btn_y + btn_h });
        PERCENT_CANCEL_R.set(RECT {
            left: width - s(PAD) - btn_w * 2 - s(8),
            top: btn_y,
            right: width - s(PAD) - btn_w - s(8),
            bottom: btn_y + btn_h,
        });
        let close_btn = s(28);
        PERCENT_CLOSE_R.set(RECT {
            left: width - s(PAD) - close_btn,
            top: (s(HEADER) - close_btn) / 2,
            right: width - s(PAD),
            bottom: (s(HEADER) - close_btn) / 2 + close_btn,
        });

        let _ = SetFocus(Some(edit));
        let _ = InvalidateRect(Some(window), None, false);

        let mut message = MSG::default();
        while !PERCENT_DONE.get() && GetMessageW(&mut message, None, 0, 0).0 > 0 {
            if !IsDialogMessageW(window, &message).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
            if !IsWindow(Some(window)).as_bool() {
                break;
            }
        }

        if IsWindow(Some(window)).as_bool() {
            close_dialog(window);
        }
        let _ = DeleteObject(font.into());
        PERCENT_EDIT.set(HWND(std::ptr::null_mut()));
        DPI.set(prev_dpi);

        match PERCENT_RESULT.get() {
            Some(v) if (1..=100).contains(&v) => PromptOutcome::Ok(v),
            Some(_) => PromptOutcome::Invalid,
            None => PromptOutcome::Cancel,
        }
    }
}

fn read_percent_edit() -> Option<i32> {
    unsafe {
        let edit = PERCENT_EDIT.get();
        if edit.is_invalid() {
            return None;
        }
        let len = GetWindowTextLengthW(edit);
        if len <= 0 {
            return None;
        }
        let mut buf = vec![0u16; len as usize + 1];
        let n = GetWindowTextW(edit, &mut buf);
        if n <= 0 {
            return None;
        }
        let text = String::from_utf16_lossy(&buf[..n as usize]);
        text.trim().parse().ok()
    }
}

fn paint_setup_percent(window: HWND) {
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
        SetBkMode(memory, TRANSPARENT);

        let title = dialog_face_font(s(15), FW_SEMIBOLD.0 as i32);
        let body = dialog_face_font(s(14), FW_NORMAL.0 as i32);
        let icons = icon_font(s(16));
        let header_h = s(HEADER);
        let brand = s(DEVICE_ICON);
        crate::app_icon::draw(memory, s(PAD) + (s(DEVICE_ICON) - brand) / 2, (header_h - brand) / 2, brand);
        let _ = SelectObject(memory, title.into());
        SetTextColor(memory, COLORREF(theme().text));
        let heading = wide(&tr("Battery percent"));
        let _ = TextOutW(memory, text_column(), ui_fonts::cap_centered_y(memory, header_h / 2), &heading);

        let close = PERCENT_CLOSE_R.get();
        let hover = PERCENT_HOVER.get();
        let close_color = if hover == 3 { colorref(CORAL) } else { COLORREF(theme().icon_muted) };
        icons::draw(
            memory,
            Icon::Close,
            close.left + (close.right - close.left - s(16)) / 2,
            close.top + (close.bottom - close.top - s(16)) / 2,
            s(16),
            close_color,
        );

        let _ = SelectObject(memory, body.into());
        SetTextColor(memory, COLORREF(theme().icon));
        let prompt = tr("Type the battery % you see on the device now (1–100).\nThis is not the device name.");
        draw_wrapped(memory, &prompt, RECT { left: s(PAD), top: header_h + s(14), right: client.right - s(PAD), bottom: header_h + s(78) });

        let edit_w = s(84);
        let unit_w = s(140);
        let row_w = edit_w + s(12) + unit_w;
        let edit_x = ((client.right - row_w) / 2).max(s(PAD));
        let label_x = edit_x + edit_w + s(12);
        // Level with the edit box beside it (created at HEADER + 88, 34 high).
        let label_y = ui_fonts::cap_centered_y(memory, header_h + s(88) + s(34) / 2);
        let _ = SelectObject(memory, body.into());
        SetTextColor(memory, crate::theme::chrome_accent());
        let pct = wide("%");
        let _ = TextOutW(memory, label_x, label_y, &pct);
        SetTextColor(memory, COLORREF(theme().text_muted));
        let unit = wide(&tr("Battery percent"));
        let _ = TextOutW(memory, label_x + s(18), label_y, &unit);

        draw_mint_button(memory, body, PERCENT_OK_R.get(), "OK", true, hover == 1);
        draw_mint_button(memory, body, PERCENT_CANCEL_R.get(), &tr("Cancel"), false, hover == 2);

        let _ = BitBlt(hdc, 0, 0, client.right, client.bottom, Some(memory), 0, 0, SRCCOPY);
        let _ = SelectObject(memory, previous);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteObject(title.into());
        let _ = DeleteObject(body.into());
        let _ = DeleteObject(icons.into());
        let _ = DeleteDC(memory);
        let _ = ReleaseDC(Some(window), hdc);
    }
}

fn percent_hit(point: POINT) -> u8 {
    if point_in_rect(point, PERCENT_OK_R.get()) {
        1
    } else if point_in_rect(point, PERCENT_CANCEL_R.get()) {
        2
    } else if point_in_rect(point, PERCENT_CLOSE_R.get()) {
        3
    } else {
        0
    }
}

fn finish_percent(window: HWND, accept: bool) {
    if accept {
        PERCENT_RESULT.set(read_percent_edit());
    } else {
        PERCENT_RESULT.set(None);
    }
    PERCENT_DONE.set(true);
    close_dialog(window);
}

unsafe extern "system" fn setup_percent_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match message {
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let _ = BeginPaint(window, &mut ps);
                paint_setup_percent(window);
                let _ = EndPaint(window, &ps);
                LRESULT(0)
            }
            WM_CTLCOLOREDIT => {
                let hdc = HDC(wparam.0 as *mut _);
                SetTextColor(hdc, COLORREF(theme().text));
                SetBkColor(hdc, COLORREF(theme().edit_bg));
                LRESULT(edit_brush().0 as isize)
            }
            WM_MOUSEMOVE => {
                let hit = percent_hit(client_point(lparam));
                if PERCENT_HOVER.replace(hit) != hit {
                    let _ = InvalidateRect(Some(window), None, false);
                }
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                let point = client_point(lparam);
                if point_in_header(point) && !point_in_rect(point, PERCENT_CLOSE_R.get()) {
                    begin_caption_drag(window);
                }
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                match percent_hit(client_point(lparam)) {
                    1 => finish_percent(window, true),
                    2 | 3 => finish_percent(window, false),
                    _ => {}
                }
                LRESULT(0)
            }
            WM_KEYDOWN if wparam.0 == VK_RETURN.0 as usize => {
                finish_percent(window, true);
                LRESULT(0)
            }
            WM_KEYDOWN if wparam.0 == VK_ESCAPE.0 as usize => {
                finish_percent(window, false);
                LRESULT(0)
            }
            WM_CLOSE => {
                finish_percent(window, false);
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            _ => DefWindowProcW(window, message, wparam, lparam),
        }
    }
}

/// Drop cached theme brushes after light/dark flips so edit controls pick up the new fill.
pub fn on_theme_changed() {
    reset_edit_brush();
}

pub fn refresh_if_open(readings: &[DeviceStatus], hidden: &BTreeSet<String>, low_battery: i32, settings: SettingsState) {
    let hwnd = WINDOW.get();
    if hwnd.is_invalid() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return;
    }
    // Avoid fighting an in-progress rename or drag with a structural refresh.
    let keep_edit_key = EDIT.with(|e| e.borrow().as_ref().map(|edit| edit.key.clone()));
    if ROW_DRAG.with(|d| d.borrow().as_ref().is_some_and(|drag| drag.active)) {
        // Live drag owns the order; only refresh hidden/settings metadata.
        VIEW.with(|view| {
            if let Some(current) = view.borrow_mut().as_mut() {
                current.hidden = hidden.clone();
                current.low_battery = low_battery;
                current.settings = settings;
            }
        });
        unsafe {
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
        return;
    }
    if keep_edit_key.is_some() {
        cancel_edit();
    }
    LIGHTS_OPEN.set(settings.lights_open);
    OFFLINE_OPEN.set(settings.offline_open);
    EXPANDED.with(|set| *set.borrow_mut() = settings.expanded.clone());
    POINTER.set(gearbar::pointer::read());
    VIEW.with(|view| {
        *view.borrow_mut() =
            Some(View { readings: grouped(readings), hidden: hidden.clone(), low_battery, settings, audio: read_audio(readings) })
    });
    fit_to_content(hwnd);
    unsafe {
        crate::fluent::prepare_popup(hwnd);
        let _ = InvalidateRect(Some(hwnd), None, false);
        if settings_is_open() {
            let settings = SETTINGS_HWND.get();
            crate::fluent::prepare_popup(settings);
            let client_w = settings_panel_width();
            let client_h = settings_panel_height();
            let mut outer = RECT { left: 0, top: 0, right: client_w, bottom: client_h };
            let _ = AdjustWindowRectEx(&mut outer, WS_POPUP, false, WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE);
            let _ = SetWindowPos(
                settings,
                None,
                0,
                0,
                outer.right - outer.left,
                outer.bottom - outer.top,
                SWP_NOMOVE | SWP_NOACTIVATE | SWP_NOZORDER,
            );
            let _ = InvalidateRect(Some(settings), None, false);
        }
        if monitors_is_open() {
            crate::fluent::prepare_popup(MONITORS_HWND.get());
            let _ = InvalidateRect(Some(MONITORS_HWND.get()), None, false);
        }
        if languages_is_open() {
            let languages = LANGUAGES_HWND.get();
            crate::fluent::prepare_popup(languages);
            let choices = gearbar::i18n::language_menu_choices();
            let client_w = languages_panel_width();
            let client_h = languages_panel_height(choices.len());
            let mut outer = RECT { left: 0, top: 0, right: client_w, bottom: client_h };
            let _ = AdjustWindowRectEx(&mut outer, WS_POPUP, false, WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE);
            let _ = SetWindowPos(
                languages,
                None,
                0,
                0,
                outer.right - outer.left,
                outer.bottom - outer.top,
                SWP_NOMOVE | SWP_NOACTIVATE | SWP_NOZORDER,
            );
            let _ = InvalidateRect(Some(languages), None, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render_test::render_to;
    use gearbar::device::DeviceKind;

    fn sample() -> Vec<DeviceStatus> {
        let device = |name: &str, kind, percent, via: &str| DeviceStatus {
            name: name.into(),
            key: name.into(),
            kind,
            percent,
            via: via.into(),
            ..Default::default()
        };
        vec![
            DeviceStatus { charging: true, ..device("Razer Kraken V4", DeviceKind::Headset, 64, "2.4 GHz receiver") },
            device("Razer Basilisk V3 Pro", DeviceKind::Mouse, 12, "Razer receiver"),
            DeviceStatus { asleep: true, ..device("DualSense", DeviceKind::Gamepad, 65, "Bluetooth") },
            device("WF-1000XM5", DeviceKind::Earbuds, 80, "Bluetooth"),
        ]
    }

    /// Kraken: headphones on, microphone muted. Earbuds: microphone not allowed (stereo kept).
    fn sample_audio() -> HashMap<String, DeviceAudio> {
        use gearbar::audio_endpoints::FlowState;
        let on = FlowState { disallowed: false, live: true, muted: Some(false) };
        HashMap::from([
            ("Razer Kraken V4".to_string(), DeviceAudio { output: Some(on), input: Some(FlowState { muted: Some(true), ..on }) }),
            (
                "WF-1000XM5".to_string(),
                DeviceAudio { output: Some(on), input: Some(FlowState { disallowed: true, live: false, muted: None }) },
            ),
        ])
    }

    fn sample_view() -> View {
        // Every device's options unfolded, so the renders show them.
        EXPANDED.with(|set| *set.borrow_mut() = sample().iter().map(|r| r.key.clone()).collect());
        POINTER.set(gearbar::pointer::PointerState { speed: 12, precision: true });
        View {
            readings: grouped(&sample()),
            hidden: BTreeSet::new(),
            low_battery: 15,
            audio: sample_audio(),
            settings: SettingsState {
                widget: true,
                startup: true,
                light: false,
                show_offline: false,
                strip_style: 0,
                low_battery: 15,
                keep_last: 1,
                language: "auto".into(),
                monitors: vec![
                    MonitorChoice { id: "1".into(), label: "Display 1".into(), placement: DisplayPlacement::Right, connected: true },
                    MonitorChoice { id: "2".into(), label: "Display 2".into(), placement: DisplayPlacement::Off, connected: true },
                ],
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
            },
        }
    }

    /// Shows the flyout for a few seconds (no focus, no mouse capture), folds and unfolds
    /// "Disconnected devices" and a mouse's options, and records every composed frame: the
    /// command bar at the bottom must stay put. Prints where it was in each frame.
    #[test]
    #[ignore]
    fn fold_keeps_the_command_bar_still() {
        use crate::frame_capture::{record, save_strip};
        use std::sync::{Arc, atomic::AtomicBool};
        use std::time::{Duration, Instant};
        unsafe {
            let _ = windows::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(
                windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
            );
        }
        let pump = |ms: u64| {
            let end = Instant::now() + Duration::from_millis(ms);
            while Instant::now() < end {
                unsafe {
                    let mut message = MSG::default();
                    while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                        let _ = TranslateMessage(&message);
                        DispatchMessageW(&message);
                    }
                    let left = end.saturating_duration_since(Instant::now()).as_millis() as u32;
                    MsgWaitForMultipleObjects(None, false, left.min(5), QS_ALLINPUT);
                }
            }
        };
        let mut readings = sample();
        for name in ["Xbox Controller", "MX Master 3S", "Keychron K2", "AirPods Pro", "G Pro X Superlight"] {
            readings.push(DeviceStatus {
                name: name.into(),
                key: name.into(),
                kind: DeviceKind::Mouse,
                percent: 50,
                via: "Bluetooth".into(),
                connected: false,
                ..Default::default()
            });
        }
        let mut settings = sample_view().settings;
        settings.offline_open = false;
        settings.expanded = Default::default();
        let work = work_area_at(POINT { x: 0, y: 0 });
        let anchor = POINT { x: work.right - 200, y: work.bottom + 4 };
        let (tx, _rx) = mpsc::channel();
        PASSIVE.set(true);
        open(HWND::default(), anchor, &readings, &BTreeSet::new(), 15, settings, tx);
        let window = WINDOW.get();
        pump(700);
        if let Ok(dir) = std::env::var("GEARBAR_RENDER_DIR") {
            let mut r = RECT::default();
            unsafe {
                let _ = GetWindowRect(window, &mut r);
            }
            let around = RECT { left: r.left - 24, top: r.top - 24, right: r.right + 24, bottom: r.bottom + 24 };
            crate::frame_capture::snapshot(&std::path::Path::new(&dir).join("look.bmp"), around);
        }
        // Hover and the like repaint by invalidating: the window must still get WM_PAINT.
        let paints = PAINTS.get();
        unsafe {
            let _ = InvalidateRect(Some(window), None, false);
        }
        pump(50);
        println!("WM_PAINT after an invalidation: {}", PAINTS.get() - paints);
        assert!(crate::anim::layered_opacity(window).is_some(), "the flyout presents with UpdateLayeredWindow");
        let mut rect = RECT::default();
        unsafe {
            let _ = GetWindowRect(window, &mut rect);
        }
        let area = RECT { left: rect.left, top: work.top, right: rect.right, bottom: rect.bottom };
        let stop = Arc::new(AtomicBool::new(false));
        let recorder = record(area, stop.clone());
        pump(300);
        let mut marks = vec![("start", Instant::now())];
        marks.push(("unfold disconnected", Instant::now()));
        toggle_offline(window);
        pump(500);
        marks.push(("fold disconnected", Instant::now()));
        toggle_offline(window);
        pump(500);
        marks.push(("unfold mouse", Instant::now()));
        toggle_options(window, "Razer Basilisk V3 Pro".into());
        pump(500);
        marks.push(("fold mouse", Instant::now()));
        toggle_options(window, "Razer Basilisk V3 Pro".into());
        pump(500);
        marks.push(("end", Instant::now()));
        stop.store(true, std::sync::atomic::Ordering::Release);
        let frames = recorder.join().unwrap().expect("recording");
        // A child window showing (the rename box, the icon search): the flyout paints meanwhile,
        // and goes back to layered updates once it is gone.
        let child = unsafe {
            CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!(""), WS_CHILD | WS_VISIBLE, 0, 0, 10, 10, Some(window), None, None, None)
                .unwrap()
        };
        unsafe {
            let _ = InvalidateRect(Some(window), None, false);
        }
        pump(50);
        assert!(crate::anim::layered_opacity(window).is_none(), "painted while a child shows");
        unsafe {
            let _ = DestroyWindow(child);
            let _ = InvalidateRect(Some(window), None, false);
        }
        pump(50);
        assert!(crate::anim::layered_opacity(window).is_some(), "layered again without children");
        close();
        pump(300);
        assert!(!unsafe { IsWindow(Some(window)) }.as_bool(), "closed and destroyed");
        assert!(crate::anim::layered_opacity(window).is_none());
        PASSIVE.set(false);

        // The command bar as it was before anything moved.
        let bar = s(FOOTER) as usize;
        let bottom = (rect.bottom - area.top) as usize;
        let reference = frames.iter().rev().find(|f| f.at < marks[1].1).expect("a frame before the fold");
        let shift_of = |frame: &crate::frame_capture::Frame| -> (i32, u32) {
            let mut best = (0, u32::MAX);
            for d in -200i32..=200 {
                let mut sum = 0u32;
                let mut n = 0u32;
                for y in (bottom - bar)..bottom - 2 {
                    let yy = y as i32 + d;
                    if yy < 0 || yy as usize >= bottom {
                        sum = u32::MAX;
                        break;
                    }
                    for x in (8..frame.width - 8).step_by(3) {
                        sum += (frame.at(x, yy as usize) as i32 - reference.at(x, y) as i32).unsigned_abs();
                        n += 1;
                    }
                }
                if sum != u32::MAX && n > 0 && sum / n < best.1 {
                    best = (d, sum / n);
                }
            }
            best
        };
        let mut moved = Vec::new();
        for pair in marks.windows(2).skip(1) {
            let (name, from) = pair[0];
            let to = pair[1].1;
            let seen: Vec<_> = frames.iter().filter(|f| f.at >= from && f.at < to).collect();
            let line: Vec<String> = seen
                .iter()
                .map(|f| {
                    let (d, e) = shift_of(f);
                    if d != 0 {
                        moved.push(*f);
                    }
                    format!("{d}/{e}")
                })
                .collect();
            // Within the animation only (afterwards nothing changes, so no frames come).
            let ms = if name.starts_with("unfold") { crate::anim::OPEN_MS } else { crate::anim::CLOSE_MS };
            let moving: Vec<_> = seen.iter().filter(|f| f.at < from + Duration::from_millis(ms)).collect();
            let longest = moving.windows(2).map(|w| (w[1].at - w[0].at).as_secs_f32() * 1000.0).fold(0.0f32, f32::max);
            println!("{name}: {} frames, longest gap {longest:.1} ms, command bar shift/err: {}", seen.len(), line.join(" "));
        }
        if let Ok(dir) = std::env::var("GEARBAR_RENDER_DIR") {
            let mut shown: Vec<&crate::frame_capture::Frame> = vec![reference];
            shown.extend(moved.iter().take(10));
            save_strip(&std::path::Path::new(&dir).join("fold-frames.bmp"), &shown, bottom);
            let mut all: Vec<&crate::frame_capture::Frame> = frames.iter().filter(|f| f.at >= marks[1].1).step_by(4).take(12).collect();
            all.insert(0, reference);
            save_strip(&std::path::Path::new(&dir).join("fold-all.bmp"), &all, bottom);
        }
    }

    /// The battery every view draws, with and without the level inside, charging or not, at
    /// 100 % and 150 % (see `render_test` to look at it).
    #[test]
    fn battery_renders() {
        for dpi in [96, 144] {
            let (w, h) = gearbar::battery::size(dpi);
            let cell = w + 8;
            render_to(&format!("battery-{dpi}"), 6 * cell + 8, 4 * (h + 8) + 8, |memory, client| unsafe {
                let brush = CreateSolidBrush(COLORREF(0x0020_2020));
                let _ = FillRect(memory, &client, brush);
                let _ = DeleteObject(brush.into());
                for (row, (charging, level)) in [(false, false), (true, false), (false, true), (true, true)].into_iter().enumerate() {
                    for (i, percent) in [5, 25, 50, 75, 100, -1].into_iter().enumerate() {
                        let charge = if charging {
                            COLORREF(0x006C_CB5F)
                        } else if percent <= 15 {
                            COLORREF(0x006363FF)
                        } else {
                            COLORREF(0x00E0_E0E0)
                        };
                        let middle = 4 + row as i32 * (h + 8) + h / 2;
                        gearbar::battery::draw(
                            memory,
                            percent,
                            charging,
                            level,
                            4 + i as i32 * cell,
                            middle,
                            dpi,
                            COLORREF(0x00E0_E0E0),
                            charge,
                        );
                    }
                }
            });
        }
    }

    /// Renders the flyout and its cascades like the paint handlers do (dark and light, 150 %).
    #[test]
    fn flyout_renders_every_row_and_the_command_bar() {
        DPI.set(144);
        let view = sample_view();
        VIEW.with(|v| *v.borrow_mut() = Some(view.clone()));
        let width = content_width(POINT { x: 0, y: 0 }, &view.readings, &view.audio);
        let height = content_height(&view.readings, &view.audio);
        for light in [false, true] {
            crate::theme::set_light(light);
            let tag = if light { "light" } else { "dark" };
            // Dark: hover on the second device; light: hover on "Add wireless device".
            HOVER.set(if light { 2 + view.readings.len() + 1 } else { 3 });
            // Light: the pointer on the earbuds' "Allow" end.
            BUTTON_HOVER.set(None);
            render_to(&format!("flyout-{tag}"), width, height, |memory, client| {
                let (hits, tips) = render(memory, client, &view);
                // Pin + close, one row per device, three commands.
                assert_eq!(hits.len(), 2 + view.readings.len() + 3);
                // Two pills of two parts each on both audio devices, all with a tooltip.
                let audio: Vec<AudioHit> = hits.iter().flat_map(|h| h.audio.clone()).collect();
                assert_eq!(audio.len(), 8);
                assert!(audio.iter().all(|a| tips.iter().any(|t| t.rect == a.rect)));
                if light {
                    BUTTON_HOVER.set(Some(audio[7].rect));
                }
                let (index, row) = hits.iter().enumerate().find(|(_, h)| h.kind_icon.is_some()).unwrap();
                ICON_HOVER_PROBE.set(Some((index, row.kind_icon.unwrap())));
            });
            // The pointer on the first device's icon: it lights up like a button.
            let saved = (HOVER.get(), BUTTON_HOVER.get());
            if let Some((index, plate)) = ICON_HOVER_PROBE.take() {
                HOVER.set(index);
                BUTTON_HOVER.set(Some(plate));
                render_to(&format!("flyout-{tag}-icon-hover"), width, height, |memory, client| {
                    let _ = render(memory, client, &view);
                });
            }
            HOVER.set(saved.0);
            BUTTON_HOVER.set(saved.1);
            if light {
                render_to("flyout-light-hover", width, height, |memory, client| {
                    let _ = render(memory, client, &view);
                });
                BUTTON_HOVER.set(None);
            }
            SETTINGS_HOVER.set(if light { 1 } else { usize::MAX });
            render_to(&format!("settings-{tag}"), settings_panel_width(), settings_panel_height(), |memory, client| {
                assert_eq!(render_settings(memory, client, &view).len(), settings_rows(&view).len());
            });
            render_to(
                &format!("monitors-{tag}"),
                monitors_panel_width(),
                monitors_panel_height(view.settings.monitors.len()),
                |memory, client| {
                    assert!(!render_monitors(memory, client, &view).is_empty());
                },
            );
            let languages = gearbar::i18n::language_menu_choices().len();
            render_to(&format!("languages-{tag}"), languages_panel_width(), languages_panel_height(languages), |memory, client| {
                assert_eq!(render_languages(memory, client, &view).len(), languages);
            });
        }
        crate::theme::set_light(false);
        HOVER.set(usize::MAX);
        SETTINGS_HOVER.set(usize::MAX);
        VIEW.with(|v| *v.borrow_mut() = None);
    }

    /// Every glyph of the icon font with its code point under it (missing ones, drawn as the
    /// font's empty box, left out), to look icons up: `glyph-sheet-N`.
    #[test]
    #[ignore]
    fn glyph_sheet() {
        if let Ok(list) = std::env::var("GEARBAR_GLYPHS") {
            let found: Vec<char> =
                list.split(',').filter_map(|h| u32::from_str_radix(h.trim(), 16).ok()).filter_map(char::from_u32).collect();
            let size: i32 = std::env::var("GEARBAR_GLYPH_SIZE").ok().and_then(|v| v.parse().ok()).unwrap_or(64);
            let (cell_w, cell_h, columns) = (size + 32, size + 32, 12);
            let label = ui_fonts::ui_regular(-14);
            let rows = found.len().div_ceil(columns);
            render_to("glyph-candidates", columns as i32 * cell_w, rows as i32 * cell_h, |memory, client| unsafe {
                let brush = CreateSolidBrush(COLORREF(0x0020_2020));
                let _ = FillRect(memory, &client, brush);
                let _ = DeleteObject(brush.into());
                SetBkMode(memory, TRANSPARENT);
                let _ = SelectObject(memory, label.into());
                SetTextColor(memory, COLORREF(0x0090_9090));
                for (i, c) in found.iter().enumerate() {
                    let (x, y) = ((i % columns) as i32 * cell_w, (i / columns) as i32 * cell_h);
                    icons::draw_glyph(memory, *c, x + (cell_w - size) / 2, y + 4, size, COLORREF(0x00FF_FFFF));
                    let _ = TextOutW(memory, x + 30, y + size + 10, &wide(&format!("{:X}", *c as u32)));
                }
            });
            return;
        }
        let size = 24;
        let (cell_w, cell_h, columns) = (48, 46, 36);
        let missing = icons::glyph_mask('\u{E000}', size);
        let found: Vec<char> = (0xE700u32..0xF900)
            .filter_map(char::from_u32)
            .filter(|&c| icons::glyph_mask(c, size).is_some_and(|m| m.iter().any(|&a| a > 0) && Some(&m) != missing.as_ref()))
            .collect();
        let label = ui_fonts::ui_regular(-11);
        for (sheet, chunk) in found.chunks(columns * 12).enumerate() {
            let rows = chunk.len().div_ceil(columns);
            render_to(&format!("glyph-sheet-{sheet}"), columns as i32 * cell_w, rows as i32 * cell_h, |memory, client| unsafe {
                let brush = CreateSolidBrush(COLORREF(0x0020_2020));
                let _ = FillRect(memory, &client, brush);
                let _ = DeleteObject(brush.into());
                SetBkMode(memory, TRANSPARENT);
                let _ = SelectObject(memory, label.into());
                SetTextColor(memory, COLORREF(0x0090_9090));
                for (i, c) in chunk.iter().enumerate() {
                    let (x, y) = ((i % columns) as i32 * cell_w, (i / columns) as i32 * cell_h);
                    icons::draw_glyph(memory, *c, x + (cell_w - size) / 2, y + 2, size, COLORREF(0x00FF_FFFF));
                    let _ = TextOutW(memory, x + 10, y + 29, &wide(&format!("{:X}", *c as u32)));
                }
            });
        }
    }

    thread_local! {
        static ICON_HOVER_PROBE: Cell<Option<(usize, RECT)>> = const { Cell::new(None) };
    }

    /// Every device icon side by side (then the font's pen, eye and check for comparison), at the
    /// sizes the flyout uses and large, to compare size and weight.
    #[test]
    fn device_icons_render() {
        let mut list: Vec<Icon> = gearbar::device_icons::CHOICES.iter().map(|c| c.icon).collect();
        list.extend([Icon::Pen, Icon::Eye, Icon::Check]);
        for size in [16, 18, 24, 36, 96] {
            let per_row = 11;
            let rows = list.len().div_ceil(per_row);
            let cell = size + size / 2;
            render_to(&format!("device-icons-{size}"), per_row as i32 * cell + 8, rows as i32 * cell + 8, |memory, client| unsafe {
                let brush = CreateSolidBrush(COLORREF(0x0020_2020));
                let _ = FillRect(memory, &client, brush);
                let _ = DeleteObject(brush.into());
                for (i, icon) in list.iter().enumerate() {
                    let (col, row) = ((i % per_row) as i32, (i / per_row) as i32);
                    icons::draw(memory, *icon, 4 + col * cell, 4 + row * cell, size, COLORREF(0x00FF_FFFF));
                }
            });
            // Fitted like every device icon is drawn: all as tall as the box.
            let devices: Vec<Icon> = gearbar::device_icons::CHOICES.iter().map(|c| c.icon).collect();
            render_to(
                &format!("device-fit-{size}"),
                per_row as i32 * cell + 8,
                devices.len().div_ceil(per_row) as i32 * cell + 8,
                |memory, client| unsafe {
                    let brush = CreateSolidBrush(COLORREF(0x0020_2020));
                    let _ = FillRect(memory, &client, brush);
                    let _ = DeleteObject(brush.into());
                    for (i, icon) in devices.iter().enumerate() {
                        let (col, row) = ((i % per_row) as i32, (i / per_row) as i32);
                        let (w, h) = icons::device_size(*icon, size);
                        assert!(h <= size && w <= size * 5 / 4, "{icon:?} {w}x{h} in {size}");
                        icons::draw_device(memory, *icon, 4 + col * cell + size / 4, 4 + row * cell, size, COLORREF(0x00FF_FFFF));
                    }
                },
            );
        }
    }

    /// Options folded: only chevrons, no buttons; the mouse unfolded shows its two settings.
    #[test]
    fn device_options_fold() {
        DPI.set(144);
        let view = sample_view();
        let unfolded = content_height(&view.readings, &view.audio);
        EXPANDED.with(|set| set.borrow_mut().clear());
        let folded = content_height(&view.readings, &view.audio);
        assert!(folded < unfolded);
        let (width, height) = (s(402), folded);
        render_to("flyout-options-folded", width, height, |memory, client| {
            let (hits, _) = render(memory, client, &view);
            assert!(hits.iter().all(|h| h.audio.is_empty() && h.options.is_empty()));
            assert!(hits.iter().filter(|h| h.fold.is_some()).count() >= 2);
        });
        let mouse = view.readings.iter().find(|r| is_mouse(r)).unwrap().key.clone();
        EXPANDED.with(|set| {
            set.borrow_mut().insert(mouse);
        });
        POINTER.set(gearbar::pointer::PointerState { speed: 10, precision: false });
        let height = content_height(&view.readings, &view.audio);
        assert_eq!(height, folded + 2 * s(AUDIO_ROW));
        render_to("flyout-mouse-options", width, height, |memory, client| {
            let (hits, _) = render(memory, client, &view);
            let options: Vec<OptionHit> = hits.iter().flat_map(|h| h.options.clone()).collect();
            assert_eq!(options.len(), 2);
        });
        EXPANDED.with(|set| set.borrow_mut().clear());
        DPI.set(96);
    }

    /// The "Lighting" section between the devices in use and "Disconnected devices": folded, one
    /// light unfolded, half unfolded, scrolled.
    #[test]
    fn lighting_section_renders() {
        DPI.set(144);
        let view = sample_view();
        VIEW.with(|v| *v.borrow_mut() = Some(view.clone()));
        EXPANDED.with(|set| set.borrow_mut().clear());
        let without = content_height(&view.readings, &view.audio);
        LIGHTS.with(|l| *l.borrow_mut() = lighting::sample());
        let folded = content_height(&view.readings, &view.audio);
        assert_eq!(folded, without + s(GROUP_H) + 4 * s(ROW));
        // The whole section folds down to its header.
        LIGHTS_OPEN.set(false);
        assert_eq!(content_height(&view.readings, &view.audio), without + s(GROUP_H));
        LIGHTS_OPEN.set(true);
        let key = "light:keyboard";
        let width = s(402);
        OFFLINE_OPEN.set(true);
        for (name, part, light) in [("folded", 0.0, false), ("half", 0.5, false), ("open", 1.0, false), ("open-light", 1.0, true)] {
            crate::theme::set_light(light);
            FOLD_ANIM.with(|a| *a.borrow_mut() = Some((key.into(), part, true)));
            EXPANDED.with(|set| {
                set.borrow_mut().insert(key.into());
            });
            let height = content_height(&view.readings, &view.audio);
            render_to(&format!("flyout-lights-{name}"), width, height, |memory, client| {
                let (hits, tips) = render(memory, client, &view);
                // Layout and hits agree: the command bar starts where the list ends.
                assert_eq!(hits.last().unwrap().top, height - s(FOOTER));
                assert_eq!(hits.len(), 2 + view.readings.len() + 1 + 1 + 4 + 3);
                for pair in hits.windows(2).filter(|p| p[1].light.is_some() || p[0].light.is_some()) {
                    assert!(pair[1].top >= pair[0].bottom || pair[0].chrome.is_some());
                }
                let rows: Vec<&RowHit> = hits.iter().filter(|h| h.light.is_some()).collect();
                assert_eq!(rows.len(), 4);
                assert!(rows.iter().all(|r| r.device_key.is_none() && r.action.is_none() && r.fold.is_some()));
                let options = rows[1].options.len();
                assert_eq!(options == 1 + 2 + SWATCHES.len() + 13, part == 1.0, "{name}: {options}");
                assert!(rows.iter().all(|r| r.options.iter().all(|o| o.rect().bottom <= r.bottom && o.rect().top >= r.top)));
                assert!(tips.iter().any(|t| t.rect == rows[1].fold.unwrap()));
                // The picker's row lookup agrees with the painted rows under the section.
                for hit in hits.iter().filter(|h| h.device_key.is_some()) {
                    assert_eq!(row_top_of(&view.readings, &view.audio, hit.device_key.as_deref().unwrap()), Some(hit.top));
                }
                // Hit testing as the window procedure does it.
                HITS.set(hits.clone());
                let mid = |r: RECT| POINT { x: (r.left + r.right) / 2, y: (r.top + r.bottom) / 2 };
                assert_eq!(fold_hit_at(mid(rows[1].fold.unwrap())).as_deref(), Some(key));
                for row in &rows {
                    for option in &row.options {
                        assert!(light_hit_at(mid(option.rect())).is_some_and(|(k, h)| Some(k) == row.light && h == *option));
                        assert!(option_hit_at(mid(option.rect())) == Some(*option), "hovers");
                    }
                    assert!(device_index_at(row.top + 1).is_none(), "not a drag target");
                    assert!(!is_settings_row(mid(row.fold.unwrap())));
                }
            });
        }
        FOLD_ANIM.with(|a| *a.borrow_mut() = None);
        // Scrolled: nothing of the section reacts under the header or the command bar.
        let height = content_height(&view.readings, &view.audio) - s(200);
        LIST_SCROLL.set(s(120));
        render_to("flyout-lights-scrolled", width, height, |memory, client| {
            let (hits, _) = render(memory, client, &view);
            for hit in hits.iter().filter(|h| h.light.is_some()) {
                assert!(hit.top >= s(HEADER) && hit.bottom <= height - s(FOOTER));
            }
        });
        // The narrowest flyout still fits every swatch.
        LIST_SCROLL.set(0);
        let height = content_height(&view.readings, &view.audio);
        render_to("flyout-lights-narrow", s(MIN_WIDTH), height, |memory, client| {
            let (hits, _) = render(memory, client, &view);
            let swatches: Vec<RECT> =
                hits.iter().flat_map(|h| h.options.iter()).filter(|o| matches!(o, OptionHit::Swatch { .. })).map(|o| o.rect()).collect();
            assert!(swatches.windows(2).all(|p| p[1].left - p[0].right >= s(PAIR_GAP)));
        });
        // All rows unfolded, one with two lines of effects, one asleep and one taken over.
        EXPANDED.with(|set| set.borrow_mut().extend(["light:*", "light:case"].map(String::from)));
        LIGHTS.with(|l| {
            let mut lights = l.borrow_mut();
            lights[0].look.color = 0x0000_FF00;
            (lights[0].note, lights[1].note) = (Note::Overridden, Note::Asleep);
        });
        let height = content_height(&view.readings, &view.audio);
        render_to("flyout-lights-all", width, height, |memory, client| {
            let (hits, _) = render(memory, client, &view);
            assert_eq!(hits.last().unwrap().top, height - s(FOOTER));
            let of = |key: &str| hits.iter().find(|h| h.light.as_deref() == Some(key)).unwrap();
            assert_eq!(of("light:case").options.iter().filter(|o| matches!(o, OptionHit::Effect { .. })).count(), 14);
            // A click on the name line folds, one between the options does not.
            HITS.set(hits.clone());
            let row = of(lighting::ALL);
            assert_eq!(light_header_at(POINT { x: s(80), y: row.top + 1 }).as_deref(), Some(lighting::ALL));
            assert_eq!(light_header_at(POINT { x: s(80), y: row.top + s(ROW) + 1 }), None);
        });
        // The slider maps both ways, without a window.
        for level in 1..=100 {
            let (l, r) = (100, 500);
            slide(HWND::default(), l + (r - l) * level / 100, &SliderDrag::Brightness(key.into(), l, r), false);
            assert_eq!(i32::from(LIGHTS.with(|x| x.borrow()[0].look.brightness)), level);
        }
        LIGHTS.with(|l| l.borrow_mut().clear());
        EXPANDED.with(|set| set.borrow_mut().clear());
        OFFLINE_OPEN.set(false);
        HITS.set(Vec::new());
        VIEW.with(|v| *v.borrow_mut() = None);
        crate::theme::set_light(false);
        DPI.set(96);
    }

    /// A list taller than the flyout scrolls between the fixed header and command bar.
    #[test]
    fn long_list_scrolls() {
        DPI.set(144);
        let view = sample_view();
        let total = content_height(&view.readings, &view.audio);
        let (width, height) = (s(402), total - s(160));
        for (name, scroll) in [("flyout-scroll-top", 0), ("flyout-scroll-bottom", i32::MAX)] {
            LIST_SCROLL.set(scroll);
            render_to(name, width, height, |memory, client| {
                let (hits, tips) = render(memory, client, &view);
                let footer = hits.iter().filter(|h| h.action.is_some() && h.top >= height - s(FOOTER)).count();
                assert!(footer >= 3, "command bar stays at the bottom");
                for hit in hits.iter().filter(|h| h.device_key.is_some()) {
                    assert!(hit.top >= s(HEADER) && hit.bottom <= height - s(FOOTER));
                }
                assert!(tips.iter().all(|tip| tip.rect.bottom <= s(HEADER)
                    || tip.rect.top >= s(HEADER) && tip.rect.bottom <= height - s(FOOTER)
                    || tip.rect.top >= height - s(FOOTER)));
            });
        }
        assert_eq!(LIST_SCROLL.get(), total - height);
        LIST_SCROLL.set(0);
        DPI.set(96);
    }

    /// How long one frame of a fold costs: the size calculation and a full render (run with
    /// --ignored; prints the times).
    #[test]
    #[ignore]
    fn fold_frame_cost() {
        DPI.set(144);
        let view = sample_view();
        VIEW.with(|v| *v.borrow_mut() = Some(view.clone()));
        let n = 50;
        let start = Instant::now();
        for _ in 0..n {
            let _ = flyout_size(POINT { x: 0, y: 0 }, &view.readings, &view.audio);
        }
        let size = start.elapsed() / n;
        let (width, height) = flyout_size(POINT { x: 0, y: 0 }, &view.readings, &view.audio);
        let mut times = Vec::new();
        render_to("fold-cost", width, height, |memory, client| {
            for _ in 0..n {
                let start = Instant::now();
                let _ = render(memory, client, &view);
                times.push(start.elapsed());
            }
        });
        let render_avg = times.iter().sum::<Duration>() / n;
        let start = Instant::now();
        for _ in 0..n {
            let fonts = [
                ui_fonts::ui_semibold(-s(15)),
                ui_fonts::ui_regular(-s(13)),
                ui_fonts::ui_bold(-s(20)),
                ui_fonts::ui_semibold(-s(11)),
                icon_font(s(16)),
                icon_font(s(14)),
                ui_fonts::ui_semibold(-s(13)),
            ];
            for font in fonts {
                unsafe {
                    let _ = DeleteObject(font.into());
                }
            }
        }
        let fonts = start.elapsed() / n;
        let time = |view: &View, label: &str| {
            let mut t = Duration::ZERO;
            render_to("fold-cost", width, height, |memory, client| {
                for _ in 0..n {
                    let start = Instant::now();
                    let _ = render(memory, client, view);
                    t += start.elapsed();
                }
            });
            println!("{label} {:?}", t / n);
        };
        let empty = View { readings: Vec::new(), ..view.clone() };
        time(&empty, "empty");
        EXPANDED.with(|set| set.borrow_mut().clear());
        time(&view, "folded");
        let one = View { readings: view.readings[..1].to_vec(), ..view.clone() };
        time(&one, "one row");
        println!("flyout_size {size:?}  render {render_avg:?}  fonts {fonts:?}");
        DPI.set(96);
    }

    /// A controller on over Bluetooth gets "Turn off" and "Remove" in its options; asleep, none.
    #[test]
    fn bluetooth_controller_can_be_turned_off() {
        DPI.set(144);
        let mut view = sample_view();
        for reading in view.readings.iter_mut().filter(|r| r.name == "DualSense") {
            reading.asleep = false;
            reading.connected = true;
            reading.bt_address = Some(0xA0AB_5112_3456);
        }
        view.readings = grouped(&view.readings);
        let pad = view.readings.iter().find(|r| r.name == "DualSense").unwrap().clone();
        assert!(can_disconnect(&pad));
        assert_eq!(options_height(&view.audio, &pad), s(AUDIO_ROW));
        let (width, height) = (s(402), content_height(&view.readings, &view.audio));
        render_to("flyout-turn-off", width, height, |memory, client| {
            let (hits, _) = render(memory, client, &view);
            let row = hits.iter().find(|h| h.device_key.as_deref() == Some(pad.key.as_str())).unwrap();
            assert!(matches!(row.options.as_slice(), [OptionHit::Disconnect(_), OptionHit::Remove(_)]));
        });
        let asleep = DeviceStatus { asleep: true, ..pad };
        assert!(!can_disconnect(&asleep));
        DPI.set(96);
    }

    /// "Disconnected devices" unfolded: the asleep controller's row under it, with the asleep
    /// headset's mute buttons disabled.
    #[test]
    fn disconnected_section_unfolds() {
        DPI.set(144);
        let mut view = sample_view();
        for reading in view.readings.iter_mut().filter(|r| r.name == "Razer Kraken V4") {
            reading.asleep = true;
        }
        view.readings = grouped(&view.readings);
        let folded = content_height(&view.readings, &view.audio);
        OFFLINE_OPEN.set(true);
        let (width, height) = natural_size(POINT { x: 0, y: 0 }, &view.readings, &view.audio);
        assert!(height > folded);
        render_to("flyout-offline-open", width, height, |memory, client| {
            let (hits, _) = render(memory, client, &view);
            assert!(hits.iter().any(|h| h.chrome == Some(ChromeHit::FoldOffline)));
            assert_eq!(hits.iter().filter(|h| h.device_key.is_some()).count(), view.readings.len());
        });
        OFFLINE_OPEN.set(false);
        render_to("flyout-offline-folded", width, folded, |memory, client| {
            let (hits, _) = render(memory, client, &view);
            assert_eq!(hits.iter().filter(|h| h.device_key.is_some()).count(), 2);
        });
        VIEW.with(|v| *v.borrow_mut() = None);
    }

    /// The icon picker under the earbuds (picked by the user), below its icon, and under the
    /// controller at the end of the list (automatic), where it opens above.
    #[test]
    fn icon_picker_renders_every_icon() {
        DPI.set(144);
        let mut view = sample_view();
        view.settings.custom_icons.insert("WF-1000XM5".into());
        // The asleep controller is in "Disconnected devices"; unfold it so its row is last.
        OFFLINE_OPEN.set(true);
        for (key, light, query) in [("WF-1000XM5", false, ""), ("DualSense", true, ""), ("DualSense", false, "xbox")] {
            crate::theme::set_light(light);
            PICKER.with(|p| {
                *p.borrow_mut() = Some(IconPicker { key: key.into(), query: query.into(), edit: HWND::default(), font: HFONT::default() })
            });
            // Every row is laid out, whatever the size of this machine's screen.
            let (width, height) = natural_size(POINT { x: 0, y: 0 }, &view.readings, &view.audio);
            let tag = format!(
                "{}-{}{}",
                key.split(' ').next().unwrap().to_lowercase(),
                if light { "light" } else { "dark" },
                if query.is_empty() { "" } else { "-search" }
            );
            BUTTON_HOVER.set(None);
            render_to(&format!("flyout-picker-{tag}"), width, height, |memory, client| {
                let (_, tips) = render(memory, client, &view);
                let picks = PICKER_HITS.take();
                let card = PICKER_CARD.get().unwrap();
                assert!(card.top >= 0 && card.bottom <= client.bottom, "{card:?} in {client:?}");
                // Margin to margin; the grid and "Detect automatically" end at the card's padding.
                assert_eq!((card.left, card.right), (s(PAD), client.right - s(PAD)));
                let auto = picks.last().unwrap();
                assert_eq!(auto.id, None);
                assert_eq!(auto.rect.right, card.right - s(PICKER_INSET));
                let icons = &picks[..picks.len() - 1];
                if query.is_empty() {
                    assert_eq!(icons.len(), gearbar::device_icons::CHOICES.len());
                    let rightmost = icons.iter().map(|p| p.rect.right).max().unwrap();
                    assert_eq!(rightmost, card.right - s(PICKER_INSET));
                } else {
                    assert_eq!(icons.iter().map(|p| p.id.unwrap()).collect::<Vec<_>>(), ["xbox"]);
                }
                assert!(icons.iter().all(|p| tips.iter().any(|t| t.rect == p.rect)));
                PICKER_HITS.set(picks);
            });
        }
        OFFLINE_OPEN.set(false);
        PICKER.with(|p| *p.borrow_mut() = None);
        PICKER_HITS.set(Vec::new());
        BUTTON_HOVER.set(None);
        crate::theme::set_light(false);
        VIEW.with(|v| *v.borrow_mut() = None);
    }
}
