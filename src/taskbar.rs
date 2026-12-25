use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{
    COLORREF, CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM,
};
use windows::Win32::Graphics::Dwm::{
    DWM_WINDOW_CORNER_PREFERENCE, DWMNCRENDERINGPOLICY, DWMNCRP_ENABLED, DWMWA_NCRENDERING_POLICY, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_ROUND, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Power::RegisterPowerSettingNotification;
use windows::Win32::System::SystemServices::GUID_POWER_SAVING_STATUS;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture, TME_HOVER, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent};
use windows::Win32::UI::Shell::{NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::BOOL;
use windows::core::{PCWSTR, w};

use gearbar::device::{self, DeviceKind, DeviceStatus, retain_missing_device};
use gearbar::lighting::Again;
use gearbar::{
    i18n::{decimal, tr, trf},
    lighting, tray_probe, ui_fonts,
    util::wide,
};

const CLASS: PCWSTR = w!("GearBarController");
const VIEW_CLASS: PCWSTR = w!("GearBarTaskbar");
const NOTICE_CLASS: PCWSTR = w!("GearBarNotice");
use crate::backup::{self, Backup, Problem};
use crate::{chart, dpi, flyout, history, preferences::Preferences, strip, support, updater};
/// A toast: a symbol (Segoe Fluent / MDL2 glyph) in its colour, a title and optional detail lines.
#[derive(Clone)]
pub struct Notice {
    glyph: char,
    color: [u8; 3],
    title: String,
    lines: Vec<String>,
    /// A bar under the text, filled 0.0..=1.0 (an update's download).
    progress: Option<f32>,
    /// What a click on the toast (not on its close glyph) does; without one a click closes it.
    action: Option<NoticeAction>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NoticeAction {
    /// Ask whether to install the update found, and install it.
    InstallUpdate,
}

impl Notice {
    fn info(title: String) -> Self {
        Self::plain(gearbar::icons::Icon::Info.glyph(), crate::theme::chrome_accent_rgb(), title, Vec::new())
    }
    /// A multi-line message (an error with its details) shows its first line as the title.
    fn warning(text: String) -> Self {
        let mut parts = text.lines().map(str::trim).filter(|line| !line.is_empty());
        let title = parts.next().unwrap_or_default().to_owned();
        let rest = parts.collect::<Vec<_>>().join(" ");
        Self::plain(gearbar::icons::Icon::Warning.glyph(), crate::theme::caution_rgb(), title, vec![rest])
    }
    fn with(icon: gearbar::icons::Icon, title: String, line: String) -> Self {
        Self::plain(icon.glyph(), crate::theme::chrome_accent_rgb(), title, vec![line])
    }
    fn plain(glyph: char, color: [u8; 3], title: String, lines: Vec<String>) -> Self {
        Self { glyph, color, title, lines, progress: None, action: None }
    }
}
const WM_PLACEMENT: u32 = WM_APP + 1;
const WM_OPEN_MENU: u32 = WM_APP + 2;
const WM_FLYOUT: u32 = WM_APP + 3;
const WM_TRAYICON: u32 = WM_APP + 4;
/// A background read finished: handle it now instead of at the next 1 s tick.
const WM_READ_DONE: u32 = WM_APP + 5;
/// The update being installed got further (`UPDATE_STEP`).
const WM_UPDATE_STEP: u32 = WM_APP + 6;
/// The toast was clicked: run its action (WPARAM: `NoticeAction` as usize).
const WM_NOTICE_ACTION: u32 = WM_APP + 7;
const TRAY_ICON_ID: u32 = 1;
const DRAG_TIMER: usize = 2;
const NOTICE_TIMER: usize = 3;
const DEVICE_CHANGE_TIMER: usize = 4;
/// One-shot: a read is due sooner than the 1 s tick (plug/unplug follow-ups).
const POLL_TIMER: usize = 5;
/// How long the lighting worker's own traffic can take.
const LIGHTS_QUIET: Duration = Duration::from_secs(3);
/// How long GearBar waits on closing for the light effects it draws to end.
const LIGHTS_END: Duration = Duration::from_millis(1500);
const RESUME_TIMER: usize = 6;
/// How long after the PC wakes up the lights are shown again: USB devices restart meanwhile.
const RESUME_MS: u32 = 5000;
/// winuser DBT_* (not always exported by the windows crate feature set we use)
const DBT_DEVICEARRIVAL: usize = 0x8000;
const DBT_DEVICEREMOVECOMPLETE: usize = 0x8004;
const DBT_DEVNODES_CHANGED: usize = 0x0007;

/// Cross-thread bridge for flyout eye toggles (receiver thread → UI via PostMessage).
static FLYOUT_TOGGLE_KEY: Mutex<Option<String>> = Mutex::new(None);
/// Cross-thread bridge for flyout inline rename (key, new name; empty name clears override).
static FLYOUT_RENAME: Mutex<Option<(String, String)>> = Mutex::new(None);
/// Cross-thread bridge for flyout drag-reorder (full preference order).
static FLYOUT_REORDER: Mutex<Option<Vec<String>>> = Mutex::new(None);
/// Device key and the icon picked for it in the flyout (`None`: back to the detected one).
static FLYOUT_ICON: Mutex<Option<(String, Option<String>)>> = Mutex::new(None);
static FLYOUT_EXPANDED: Mutex<Option<(String, bool)>> = Mutex::new(None);
static FLYOUT_MIC: Mutex<Option<(String, bool)>> = Mutex::new(None);
/// Looks chosen in the flyout and whether the last of them is final. A dragged slider sends more
/// than one before the first is handled: they add up.
static FLYOUT_LIGHTS: Mutex<(lighting::Looks, bool)> = Mutex::new((lighting::Looks::new(), false));

struct State {
    readings: Vec<DeviceStatus>,
    pending: Option<Receiver<Vec<DeviceStatus>>>,
    next: Instant,
    demo: bool,
    preferences: Preferences,
    misses: HashMap<String, u8>,
    job: Option<Receiver<Job>>,
    update: Option<updater::Release>,
    next_update: Instant,
    low_alerts: BTreeSet<String>,
    notified_update: Option<String>,
    /// USB plug/unplug asked for a presence refresh (rescan + faster poll).
    presence_urgent: bool,
    /// Extra polls after a plug/unplug — HID interfaces often settle after the Windows sound.
    device_change_followups: u8,
    /// Until then (shortly after a plug/unplug) a device that was online is not shown as off: a
    /// mouse put on its cable drops off its receiver a moment before the cable path appears.
    hold_until: Option<Instant>,
    /// Another poll is needed after the in-flight one (device-change while busy).
    poll_again: bool,
    /// Wake listening (see `check_wake`) may start again from this moment.
    next_wake_check: Instant,
    /// The running read was started by a wake signal.
    wake_poll: bool,
    /// Wake signals in a row that found every device still asleep (receiver chatter): backs off.
    false_wakes: u8,
    /// Devices seen online on the taskbar, most recent first: while nothing is online the first
    /// `keep_last` of them stay there, grey, so the widget never vanishes.
    last_online: Vec<String>,
    /// The quick read of receivers whose device is off (`check_receivers`), while it runs.
    receivers_pending: Option<Receiver<Vec<DeviceStatus>>>,
    next_receiver_check: Instant,
    /// "Fix Bluetooth sound quality": Bluetooth devices that just connected, until when their
    /// microphone is looked for (its endpoint can show up a few seconds after the connection).
    mic_fix_pending: HashMap<String, Instant>,
    mic_fix_job: Option<Receiver<Vec<(String, MicFix)>>>,
    next_mic_check: Instant,
    /// Bluetooth devices online at the last read: one that was not counts as just connected.
    bt_online: BTreeSet<String>,
    lights: Vec<lighting::Light>,
    /// The lighting worker; none with `--demo`.
    lights_worker: Option<(mpsc::Sender<lighting::Command>, Receiver<lighting::Found>)>,
    /// Counts the changes sent to the worker: an answer to an earlier one is out of date.
    lights_seq: u32,
    /// Until then the replies receivers send may be answers to the lighting worker, not a wake-up.
    lights_quiet_until: Instant,
}

/// What the sound fix found for one Bluetooth device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MicFix {
    /// Its microphone was turned off now.
    Blocked,
    /// Nothing to do: already off, or no headphones beside the microphone.
    Done,
    /// No microphone (yet): look again until the deadline.
    Wait,
}

/// How long after a Bluetooth device connects the sound fix keeps looking for its microphone.
const MIC_FIX_WINDOW: Duration = Duration::from_secs(20);

/// The sound fix's decision for one device, from what Windows has for it.
fn mic_fix_for(audio: Option<&gearbar::audio_endpoints::DeviceAudio>) -> Option<bool> {
    // Some(true): turn the microphone off; Some(false): nothing to do; None: wait.
    let audio = audio?;
    match (audio.output, audio.input) {
        (Some(_), Some(input)) => Some(!input.disallowed),
        (None, Some(_)) => Some(false),
        _ => None,
    }
}

/// Turns off the microphone of each Bluetooth device (key) that also plays sound. Worker thread.
fn run_mic_fix(keys: Vec<String>) -> Vec<(String, MicFix)> {
    use gearbar::audio_endpoints::{self as audio, Flow, Owner};
    let owners: Vec<Owner> = keys.iter().map(|key| Owner { key: key.clone(), hw: None }).collect();
    let found = audio::snapshot(&owners);
    owners
        .into_iter()
        .map(|owner| {
            let outcome = match mic_fix_for(found.get(&owner.key)) {
                Some(true) if audio::set_allowed(&owner, Flow::Input, false) => MicFix::Blocked,
                Some(true) => MicFix::Wait,
                Some(false) => MicFix::Done,
                None => MicFix::Wait,
            };
            (owner.key, outcome)
        })
        .collect()
}

/// Turns the microphones of these Bluetooth devices (keys) on again.
fn allow_microphones(keys: BTreeSet<String>) {
    if keys.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        for key in keys {
            let owner = gearbar::audio_endpoints::Owner { key, hw: None };
            gearbar::audio_endpoints::set_allowed(&owner, gearbar::audio_endpoints::Flow::Input, true);
        }
    });
}

/// How often a plugged-in receiver whose device is off is asked whether the device came on.
/// Just under the 1 s tick, so timer jitter never skips a tick. About 1 ms of CPU per check.
const RECEIVER_CHECK: Duration = Duration::from_millis(900);
/// Pauses before the reads that follow a plug/unplug (ms): quick at first, while the new path
/// usually appears, then wider. Only after a USB event, so no cost while playing.
const FOLLOW_UPS: [u64; 5] = [250, 400, 600, 1000, 1500];
/// How long after a plug/unplug an online device keeps its last reading while it reads as off.
const HOLD: Duration = Duration::from_secs(3);

/// Right after a plug/unplug: a device that was online and now reads only as off/asleep, behind
/// hardware that is still plugged, keeps its last reading (missing ones are kept in `receive`).
/// A reading worth showing: one with a level, or a device on power that reports none (many headsets
/// send no level while they charge): that one shows "?" and charging, not its level from before
/// charging as asleep. Readings without either are dropped, so the device keeps its last reading
/// (dimmed as asleep or off after a while).
fn level_or_charging(mut reading: DeviceStatus) -> Option<DeviceStatus> {
    if reading.percent < 0 && reading.level_text.is_empty() && reading.connected && !reading.asleep && (reading.charging || reading.full) {
        if reading.full {
            reading.percent = 100;
        } else {
            reading.level_text = "?".into();
        }
    }
    (reading.percent >= 0 || !reading.level_text.is_empty()).then_some(reading)
}

fn hold_online(observed: &mut Vec<DeviceStatus>, previous: &[DeviceStatus], plugged: impl Fn((u16, u16)) -> bool) {
    let online = |reading: &DeviceStatus| reading.connected && !reading.asleep;
    for before in previous {
        if !online(before) || !before.hw.is_some_and(&plugged) {
            continue;
        }
        let same: Vec<usize> = observed
            .iter()
            .enumerate()
            .filter(|(_, reading)| crate::compatible::same_physical_device(reading, before))
            .map(|(index, _)| index)
            .collect();
        if !same.is_empty() && !same.iter().any(|&index| online(&observed[index])) {
            for &index in same.iter().rev() {
                observed.remove(index);
            }
            observed.push(before.clone());
        }
    }
}

/// How often GearBar looks for a new release, and how soon it looks again after a look failed (no
/// connection, GitHub not answering).
const UPDATE_EVERY: Duration = Duration::from_secs(6 * 60 * 60);
const UPDATE_RETRY: Duration = Duration::from_secs(30 * 60);

/// The update being installed: its version and how far it got; read by the controller on
/// `WM_UPDATE_STEP` (the install runs on a worker thread).
static UPDATE_STEP: Mutex<Option<(String, updater::Step)>> = Mutex::new(None);

/// What a step changes in the toast: a new stage, or another percent of the download.
fn step_shown(step: updater::Step) -> (u8, u32) {
    match step {
        updater::Step::Download(done, Some(total)) if total > 0 => (0, (done.min(total) * 100 / total) as u32),
        updater::Step::Download(done, _) => (0, (done / (256 * 1024)) as u32),
        updater::Step::Verify => (1, 0),
        updater::Step::Install => (2, 0),
    }
}

/// Records `step` and wakes the controller when the toast would show something new.
fn report_step(controller: isize, number: &str, step: updater::Step) {
    let changed = {
        let mut slot = UPDATE_STEP.lock().unwrap_or_else(|e| e.into_inner());
        let changed = slot.as_ref().is_none_or(|(_, old)| step_shown(*old) != step_shown(step));
        *slot = Some((number.to_owned(), step));
        changed
    };
    if changed {
        unsafe {
            let _ = PostMessageW(Some(HWND(controller as _)), WM_UPDATE_STEP, WPARAM(0), LPARAM(0));
        }
    }
}

/// The toast for an update's step: a bar while downloading, then what happens next.
fn update_notice(number: &str, step: updater::Step) -> Notice {
    let mb = |bytes: u64| decimal(bytes as f64 / (1024.0 * 1024.0), 1);
    let (line, progress) = match step {
        updater::Step::Download(done, Some(total)) if total > 0 => {
            let percent = (done.min(total) * 100 / total).to_string();
            (trf("Downloading: {percent}% of {size} MB", &[("percent", &percent), ("size", &mb(total))]), done as f32 / total as f32)
        }
        updater::Step::Download(done, _) => (trf("Downloading: {size} MB", &[("size", &mb(done))]), 0.0),
        updater::Step::Verify => (tr("Checking the download..."), 1.0),
        updater::Step::Install => (tr("Installing. GearBar starts again in a moment."), 1.0),
    };
    let title = trf("Updating to GearBar {version}", &[("version", number)]);
    Notice { progress: Some(progress.clamp(0.0, 1.0)), ..Notice::with(gearbar::icons::Icon::Download, title, line) }
}

/// Asks whether to install the update found; installs it when the user agrees.
fn confirm_update() {
    let Some(number) = STATE.with(|state| state.borrow().as_ref().and_then(|s| s.update.as_ref().map(|r| r.number().to_owned()))) else {
        return;
    };
    let question = trf(
        "Install GearBar {version}?\n\nGearBar saves a copy of your settings, installs the update and starts again.",
        &[("version", &number)],
    );
    // STATE is free while the dialog runs its own message loop.
    if crate::settings_window::under_dialog(|| flyout::show_confirm_dialog(&question)) {
        start_update();
    }
}

/// Wakes the controller as soon as a background read has a result.
fn notify_read_done(controller: isize) {
    unsafe {
        let _ = PostMessageW(Some(HWND(controller as _)), WM_READ_DONE, WPARAM(0), LPARAM(0));
    }
}

enum Job {
    Report(String),
    /// With whether the user asked for the check.
    Update(Result<Option<updater::Release>, String>, bool),
    Install(Result<bool, String>),
    /// The file the user chose for a backup; None: they changed their mind.
    BackupPath(Result<Option<PathBuf>, Problem>),
    BackupSaved(Result<PathBuf, Problem>),
    BackupRead(Result<Option<Box<Backup>>, Problem>),
}

struct Drag {
    capture: HWND,
    key: Option<String>,
    started: Instant,
    phase: Option<u32>,
    origin: POINT,
    cursor: POINT,
    /// Distance from the cell's left edge to the grab point.
    grab_dx: i32,
}

/// How long the pointer rests on the widget before the card shows (Windows' tooltip delay is 400 ms).
const HOVER_CARD_MS: u32 = 400;

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
    static CONTROLLER: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
    static VIEWS: RefCell<Vec<View>> = const { RefCell::new(Vec::new()) };
    static DRAG: RefCell<Option<Drag>> = const { RefCell::new(None) };
    static NOTICE: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
    static NOTICE_CONTENT: RefCell<Option<Notice>> = const { RefCell::new(None) };
    static NOTICE_DPI: Cell<i32> = const { Cell::new(96) };
    /// The toast sits on the left of its screen (it came in from, and leaves towards, that edge).
    static NOTICE_LEFT: Cell<bool> = const { Cell::new(false) };
    /// The user closed the toast of the update being installed: it does not come back.
    static PROGRESS_HIDDEN: Cell<bool> = const { Cell::new(false) };
    /// Shell_NotifyIcon is present while the taskbar strip is hidden ("Show on the taskbar" off).
    static TRAY_VISIBLE: Cell<bool> = const { Cell::new(false) };
    /// Until then, measure the taskbar colour on every placement (after a theme change).
    static RESAMPLE_UNTIL: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// Taskbar docked on the left or right screen edge (taller than wide).
fn bar_vertical(bar: HWND) -> bool {
    let mut rect = RECT::default();
    unsafe { GetWindowRect(bar, &mut rect) }.is_ok() && rect.bottom - rect.top > rect.right - rect.left
}

/// Whether the strip window `window` sits on a vertical taskbar.
fn strip_vertical(window: HWND) -> bool {
    VIEWS.with(|views| views.borrow().iter().find(|view| view.window == window).map(|view| view.taskbar)).is_some_and(bar_vertical)
}

#[derive(Clone, Copy)]
struct View {
    taskbar: HWND,
    window: HWND,
    primary: bool,
    /// Last strip ink choice (dark glyphs on light taskbars). Forces a repaint when theme flips.
    dark_glyphs: bool,
    /// Whether `dark_glyphs` was measured (reading the screen is costly: see `place`).
    sampled: bool,
    /// Whether `dark_glyphs` holds a decided ink yet.
    ever_drawn: bool,
}

impl View {
    unsafe fn create(taskbar: HWND, primary: bool) -> Option<Self> {
        unsafe {
            let instance = GetModuleHandleW(None).ok()?;
            let window = CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_LAYERED,
                VIEW_CLASS,
                None,
                WS_CHILD,
                0,
                0,
                0,
                0,
                Some(taskbar),
                None,
                Some(instance.into()),
                None,
            )
            .ok()?;
            Some(Self { taskbar, window, primary, dark_glyphs: false, sampled: false, ever_drawn: false })
        }
    }

    unsafe fn hide(self) {
        unsafe {
            let _ = ShowWindow(self.window, SW_HIDE);
        }
    }

    unsafe fn destroy(self) {
        unsafe {
            let _ = DestroyWindow(self.window);
        }
    }
}

impl State {
    fn visible(&self) -> Vec<DeviceStatus> {
        let shown = |reading: &&DeviceStatus| self.preferences.strip_visible(&reading.key);
        let mut visible: Vec<_> = self
            .readings
            .iter()
            .filter(shown)
            // With "Show offline devices" off, gray (asleep / disconnected) entries stay in the flyout only.
            .filter(|reading| self.preferences.show_offline || (reading.connected && !reading.asleep))
            .cloned()
            .collect();
        if visible.is_empty() {
            // Nothing online: the devices online last stay, grey, so the widget does not vanish
            // (and is there at once after a restart, before the first read).
            let keep = usize::from(self.preferences.keep_last);
            visible = self
                .last_online
                .iter()
                .filter_map(|key| self.readings.iter().filter(shown).find(|reading| &reading.key == key))
                .take(keep)
                .cloned()
                .collect();
        }
        visible.sort_by_key(|reading| self.preferences.order.iter().position(|key| key == &reading.key).unwrap_or(usize::MAX));
        visible.truncate(strip::CAPACITY);
        self.preferences.apply_overrides(&mut visible);
        visible
    }

    /// All known devices for the flyout (including strip-hidden ones so the eye can re-show them).
    fn flyout_devices(&self) -> Vec<DeviceStatus> {
        let mut devices: Vec<_> = self.readings.clone();
        devices.sort_by_key(|reading| self.preferences.order.iter().position(|key| key == &reading.key).unwrap_or(usize::MAX));
        self.preferences.apply_overrides(&mut devices);
        devices
    }
    fn poll(&mut self) {
        if self.demo || self.pending.is_some() {
            self.poll_again = true;
            return;
        }
        let (sender, receiver) = mpsc::channel();
        self.pending = Some(receiver);
        // Urgent follow-ups override this in `receive` after each plug/unplug pass.
        self.next = Instant::now() + Duration::from_secs(60);
        let controller = CONTROLLER.get().0 as isize;
        std::thread::spawn(move || {
            let mut readings = crate::compatible::poll();
            if let Some(pc) = support::pc_battery() {
                readings.push(pc);
            }
            let _ = sender.send(readings);
            notify_read_done(controller);
        });
    }

    /// A device that went to sleep behind a plugged-in receiver would otherwise come back only at
    /// the next full read, up to a minute after waking. No timer: mice are caught by their first
    /// movement (raw input, `raw_wake`), other devices by the first report their receiver pushes
    /// (`hid_wake`). Both stop while the app itself reads, so its own traffic is not taken for a
    /// wake-up. Bluetooth devices reconnect through WM_DEVICECHANGE (`on_device_change`).
    fn check_wake(&mut self) {
        let idle = !self.demo && self.pending.is_none();
        let sleeping = |mice: bool| -> Vec<(u16, u16)> {
            self.readings
                .iter()
                .filter(|reading| reading.asleep && (reading.kind == DeviceKind::Mouse) == mice)
                .filter_map(|reading| reading.hw)
                .collect()
        };
        let listen = idle && Instant::now() >= self.next_wake_check;
        let mice = if listen { sleeping(true) } else { Vec::new() };
        crate::raw_wake::sync(CONTROLLER.get(), &mice);
        let others = if listen && Instant::now() >= self.lights_quiet_until { sleeping(false) } else { Vec::new() };
        crate::hid_wake::sync(&others);
        if idle && crate::hid_wake::woke() {
            self.wake_poll = true;
            self.poll();
        }
    }

    /// A device that links to a receiver which stays plugged in (a microphone turned on, a mouse
    /// switched on) sends Windows no event, so it would show only at the next full read, up to a
    /// minute later. Receivers listed with their device off are asked again every second,
    /// alone (a few milliseconds); when a device answers, a full read follows.
    fn check_receivers(&mut self) {
        if let Some(pending) = self.receivers_pending.as_ref() {
            match pending.try_recv() {
                Ok(found) => {
                    self.receivers_pending = None;
                    let came_on = found.iter().any(|reading| {
                        (reading.connected && !reading.asleep)
                            && self.readings.iter().any(|known| known.key == reading.key && (!known.connected || known.asleep))
                    });
                    if came_on {
                        self.next = Instant::now();
                        self.poll();
                    }
                }
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => self.receivers_pending = None,
            }
        }
        let now = Instant::now();
        if self.demo || self.pending.is_some() || now < self.next_receiver_check {
            return;
        }
        self.next_receiver_check = now + RECEIVER_CHECK;
        let mut ids: Vec<(u16, u16)> =
            self.readings.iter().filter(|reading| !reading.connected && !reading.asleep).filter_map(|reading| reading.hw).collect();
        ids.sort_unstable();
        ids.dedup();
        // From the cached enumeration (refreshed on every plug/unplug): no device scan per check.
        ids.retain(|id| device::hid_present(*id));
        if ids.is_empty() {
            return;
        }
        let (sender, receiver) = mpsc::channel();
        self.receivers_pending = Some(receiver);
        let controller = CONTROLLER.get().0 as isize;
        std::thread::spawn(move || {
            let _ = sender.send(device::poll_receivers(&ids));
            notify_read_done(controller);
        });
    }

    fn start_lights(&mut self) {
        if self.demo || !self.preferences.lighting {
            return;
        }
        let controller = CONTROLLER.get().0 as isize;
        // A new worker counts the changes from the start.
        self.lights_seq = 0;
        self.lights_worker = Some(lighting::start(self.preferences.lights.clone(), move || notify_read_done(controller)));
        self.scan_lights(Again::No);
    }

    /// Starts or ends the control of lights as the settings say. Without it no light is looked for
    /// or touched; an effect GearBar drew leaves one colour, as when GearBar closes.
    fn follow_lighting(&mut self) {
        if !self.preferences.lighting {
            self.stop_lights();
            self.lights.clear();
        } else if self.demo {
            self.lights = lighting::sample();
        } else if self.lights_worker.is_none() {
            self.start_lights();
        }
    }

    /// The lowest battery among the devices in use, for the light effect that shows it.
    fn tell_battery(&self) {
        let used = self.readings.iter().filter(|r| r.connected && !r.asleep && (0..=100).contains(&r.percent));
        lighting::set_battery(used.min_by_key(|r| r.percent).map(|r| (r.percent as u8, r.charging)));
    }

    /// Has the light effects GearBar draws end in good order; it closes after that.
    fn stop_lights(&mut self) {
        if let Some((commands, results)) = self.lights_worker.take() {
            let _ = commands.send(lighting::Command::Quit);
            let end = Instant::now() + LIGHTS_END;
            while results.recv_timeout(end.saturating_duration_since(Instant::now())).is_ok() {}
        }
    }

    /// Looks for lights and shows the chosen looks on new ones, and once more on those of `again`.
    fn scan_lights(&mut self, again: Again) {
        self.lights_quiet_until = Instant::now() + LIGHTS_QUIET;
        if let Some((commands, _)) = &self.lights_worker {
            let _ = commands.send(lighting::Command::Scan { again });
        }
    }

    /// Shows looks chosen in the flyout, and remembers them once the slider is let go.
    fn set_lights(&mut self, looks: lighting::Looks, settled: bool) {
        for light in &mut self.lights {
            if let Some(look) = looks.get(&light.key) {
                light.look = *look;
                light.note = lighting::Note::None;
            }
        }
        self.preferences.lights.extend(looks.clone());
        if self.demo {
            return;
        }
        if settled {
            self.preferences.save();
        }
        self.lights_seq = self.lights_seq.wrapping_add(1);
        self.lights_quiet_until = Instant::now() + LIGHTS_QUIET;
        if let Some((commands, _)) = &self.lights_worker {
            let _ = commands.send(lighting::Command::Show { seq: self.lights_seq, looks, settled });
        }
    }

    /// Takes what the lighting worker found; true when there was something. The flyout compares it
    /// with its own copy, which can be ahead of this one.
    fn check_lights(&mut self) -> bool {
        let Some((_, results)) = &self.lights_worker else { return false };
        let Some(found) = results.try_iter().last().filter(|found| found.seq == self.lights_seq) else { return false };
        self.lights = found.lights;
        // A scene the user ended in Windows' settings does not come back at the next start either.
        let ended: lighting::Looks = self
            .lights
            .iter()
            .filter(|light| found.given.contains(&light.key) && self.preferences.lights.get(&light.key) != Some(&light.look))
            .map(|light| (light.key.clone(), light.look))
            .collect();
        if !ended.is_empty() {
            self.preferences.lights.extend(ended);
            self.preferences.save();
        }
        true
    }

    /// "Fix Bluetooth sound quality": after each read, Bluetooth devices that came online (or were
    /// online at start) are queued for `check_mic_fix`, unless the user allowed their microphone.
    fn queue_mic_fix(&mut self) {
        let online: BTreeSet<String> = self
            .readings
            .iter()
            .filter(|reading| reading.key.starts_with("bt:") && reading.connected && !reading.asleep)
            .map(|reading| reading.key.clone())
            .collect();
        if self.preferences.bt_sound_fix && !self.demo {
            let deadline = Instant::now() + MIC_FIX_WINDOW;
            for key in online.difference(&self.bt_online) {
                if !self.preferences.mic_allowed.contains(key) {
                    self.mic_fix_pending.insert(key.clone(), deadline);
                }
            }
        }
        self.bt_online = online;
    }

    /// The sound fix was switched on (every Bluetooth device online now is looked at) or off (the
    /// microphones it turned off are allowed again).
    fn on_sound_fix_changed(&mut self) {
        if self.demo {
            return;
        }
        if self.preferences.bt_sound_fix {
            let deadline = Instant::now() + MIC_FIX_WINDOW;
            for key in &self.bt_online {
                if !self.preferences.mic_allowed.contains(key) {
                    self.mic_fix_pending.insert(key.clone(), deadline);
                }
            }
            self.next_mic_check = Instant::now();
        } else {
            self.mic_fix_pending.clear();
            let blocked = std::mem::take(&mut self.preferences.mic_blocked);
            self.preferences.save();
            allow_microphones(blocked);
        }
    }

    /// Puts a backup in the place of the current state, on disk and in the running program. After an
    /// error everything is as before.
    fn restore(&mut self, backup: &Backup) -> Result<(), String> {
        let mut preferences = self.preferences.restored(&backup.preferences).ok_or_else(|| Problem::Damaged.text())?;
        let before = backup::Settings::now(self.preferences.to_json());
        let folder = backup::folder().map_err(|problem| problem.text())?;
        let copy = backup::save_automatic(&folder, &before).map_err(|problem| {
            trf("The current settings could not be saved first, so nothing was changed: {error}", &[("error", &problem.text())])
        })?;
        // Microphones turned off here are still to be allowed again one day.
        preferences.mic_blocked.append(&mut self.preferences.mic_blocked.clone());
        preferences.show_somewhere(&current_displays());

        let files = backup.write_files(&folder).map_err(|problem| problem.text())?;
        let ignored = backup.ignored.as_ref().filter(|list| **list != before.ignored);
        if !ignored.is_none_or(|list| device::set_ignore_list(list)) || !preferences.save() {
            if ignored.is_some() {
                device::set_ignore_list(&before.ignored);
            }
            files.roll_back();
            return Err(tr("Windows did not save the settings."));
        }
        backup::remove_old(&folder, &copy);
        self.preferences = preferences;
        self.take_over(backup);
        Ok(())
    }

    /// The rest of a restore: what the program holds in memory, and the devices themselves.
    fn take_over(&mut self, backup: &Backup) {
        let allowed: BTreeSet<String> = self.preferences.mic_blocked.intersection(&self.preferences.mic_allowed).cloned().collect();
        self.preferences.mic_blocked.retain(|key| !allowed.contains(key));
        if !allowed.is_empty() {
            self.preferences.save();
            allow_microphones(allowed);
        }
        self.on_sound_fix_changed();
        self.follow_lighting();
        // Only the lights the backup knows: the others stay as they are.
        let mentioned = |key: &String| backup.preferences["lights"].get(key).is_some();
        let looks: lighting::Looks =
            self.preferences.lights.iter().filter(|(key, _)| mentioned(key)).map(|(k, l)| (k.clone(), *l)).collect();
        if !looks.is_empty() {
            self.set_lights(looks, true);
        }
        if let Some(rows) = &backup.remembered {
            let (devices, last_online) = crate::remembered::decode(rows);
            let here = |device: &DeviceStatus| device.connected && (!device.asleep || device.hw.is_some_and(device::hid_plugged));
            self.readings = crate::remembered::restored(&self.readings, devices, here);
            self.last_online = last_online;
            self.misses.clear();
            crate::remembered::save(&self.readings, &self.last_online);
        }
        // Read everything anew: other devices may be ignored or set up by hand now.
        device::invalidate_hid_cache();
        self.poll();
    }

    /// Runs the sound fix for queued devices (once a second, only in the 20 s after a Bluetooth
    /// device connects). True when a microphone was turned off, so the list shows it.
    fn check_mic_fix(&mut self) -> bool {
        let mut blocked_any = false;
        if let Some(job) = self.mic_fix_job.as_ref() {
            match job.try_recv() {
                Ok(results) => {
                    self.mic_fix_job = None;
                    for (key, outcome) in results {
                        match outcome {
                            MicFix::Blocked => {
                                self.preferences.mic_blocked.insert(key.clone());
                                self.mic_fix_pending.remove(&key);
                                blocked_any = true;
                            }
                            MicFix::Done => {
                                self.mic_fix_pending.remove(&key);
                            }
                            MicFix::Wait => {}
                        }
                    }
                    if blocked_any {
                        self.preferences.save();
                    }
                }
                Err(mpsc::TryRecvError::Empty) => return false,
                Err(mpsc::TryRecvError::Disconnected) => self.mic_fix_job = None,
            }
        }
        let now = Instant::now();
        self.mic_fix_pending.retain(|_, deadline| now < *deadline);
        if !self.preferences.bt_sound_fix || self.mic_fix_pending.is_empty() || now < self.next_mic_check {
            return blocked_any;
        }
        self.next_mic_check = now + Duration::from_millis(900);
        let keys: Vec<String> = self.mic_fix_pending.keys().cloned().collect();
        let (sender, receiver) = mpsc::channel();
        self.mic_fix_job = Some(receiver);
        let controller = CONTROLLER.get().0 as isize;
        std::thread::spawn(move || {
            let _ = sender.send(run_mic_fix(keys));
            notify_read_done(controller);
        });
        blocked_any
    }

    /// After each read: a read started by a wake signal that woke nothing (`wake_poll` still set)
    /// was receiver chatter, so wait longer before listening again (5 s, 15 s, then 60 s);
    /// otherwise resume listening shortly after the read.
    fn after_read_wake(&mut self) {
        let pause = if self.wake_poll {
            self.false_wakes = self.false_wakes.saturating_add(1);
            match self.false_wakes {
                1 => 5,
                2 => 15,
                _ => 60,
            }
        } else {
            2
        };
        self.wake_poll = false;
        self.next_wake_check = Instant::now() + Duration::from_secs(pause);
    }

    /// USB arrival/removal (Windows connect/disconnect sound): rescan presence and charging ASAP,
    /// then a few follow-up polls while HID interfaces finish enumerating.
    fn on_device_change(&mut self) {
        if self.demo {
            return;
        }
        device::invalidate_hid_cache();
        if let Some((commands, _)) = &self.lights_worker {
            let _ = commands.send(lighting::Command::Changed);
        }
        self.presence_urgent = true;
        self.device_change_followups = FOLLOW_UPS.len() as u8;
        self.hold_until = Some(Instant::now() + HOLD);
        self.misses.clear();
        self.next = Instant::now();
        self.poll();
    }

    fn receive(&mut self) -> bool {
        match self.pending.as_ref().map(Receiver::try_recv) {
            Some(Ok(incoming)) => {
                let mut observed: Vec<_> = incoming.into_iter().filter_map(level_or_charging).collect();
                crate::compatible::collapse_duplicates(&mut observed);
                for current in &observed {
                    self.misses.remove(&current.key);
                }
                let holding = self.hold_until.is_some_and(|until| Instant::now() < until);
                if !holding {
                    self.hold_until = None;
                }
                // Right after a plug/unplug, a device that was online and now reads as off (or is
                // missing) behind a receiver that is still plugged keeps its last reading: the
                // follow-up reads settle it within the hold.
                if holding {
                    hold_online(&mut observed, &self.readings, device::hid_plugged);
                }
                for previous in self.readings.drain(..) {
                    // Same physical device under another key/path (cable vs receiver / Nearlink) —
                    // do not keep a second gray entry beside the live one.
                    if observed.iter().any(|reading| crate::compatible::same_physical_device(reading, &previous)) {
                        continue;
                    }
                    if !observed.iter().any(|reading| reading.key == previous.key) {
                        let missed = self.misses.entry(previous.key.clone()).or_default();
                        *missed = missed.saturating_add(1);
                        // Receiver still there → asleep; hardware gone → keep gray as disconnected.
                        let plugged = previous.hw.is_some_and(device::hid_plugged);
                        if holding && plugged && previous.connected && !previous.asleep {
                            observed.push(previous);
                            continue;
                        }
                        if let Some(kept) = retain_missing_device(previous, *missed, plugged) {
                            observed.push(kept);
                        }
                    }
                }
                crate::compatible::collapse_duplicates(&mut observed);
                observed.sort_by_key(|reading| {
                    let kind = match reading.kind {
                        DeviceKind::Headset | DeviceKind::Earbuds => 0,
                        DeviceKind::Mouse => 1,
                        DeviceKind::Keyboard => 2,
                        _ => 3,
                    };
                    (!reading.connected || reading.asleep, kind, reading.name.to_lowercase())
                });
                let asleep_before: BTreeSet<String> = self.readings.iter().filter(|r| r.asleep).map(|r| r.key.clone()).collect();
                let online_before: BTreeSet<String> =
                    self.readings.iter().filter(|r| r.connected && !r.asleep).map(|r| r.key.clone()).collect();
                self.readings = observed;
                // Devices online now move to the front (in strip order); when they go off one by
                // one, the front ends up holding the last ones that were still online.
                let online: Vec<String> =
                    self.visible().into_iter().filter(|reading| reading.connected && !reading.asleep).map(|reading| reading.key).collect();
                if !online.is_empty() {
                    self.last_online.retain(|key| !online.contains(key));
                    self.last_online.splice(0..0, online);
                    self.last_online.truncate(16);
                }
                if self.wake_poll && self.readings.iter().any(|r| asleep_before.contains(&r.key) && !r.asleep && r.connected) {
                    self.false_wakes = 0;
                    self.wake_poll = false;
                }
                // Cables and receivers settle in steps, and a mouse switched on again has lost its look.
                let came_on: Vec<(u16, u16)> = self
                    .readings
                    .iter()
                    .filter(|r| r.connected && !r.asleep && !online_before.contains(&r.key))
                    .filter_map(|r| r.hw)
                    .collect();
                if !came_on.is_empty() || self.presence_urgent {
                    self.scan_lights(Again::Only(came_on));
                }
                self.after_read_wake();
                self.queue_mic_fix();
                crate::remembered::save(&self.readings, &self.last_online);
                if !self.demo {
                    history::record_all(&self.readings.iter().filter(|r| r.connected && !r.asleep).cloned().collect::<Vec<_>>());
                }
                self.pending = None;
                if self.poll_again {
                    self.poll_again = false;
                    device::invalidate_hid_cache();
                    self.poll();
                } else if self.presence_urgent {
                    // Cable/dongle paths often appear a beat after the Windows in/out sound.
                    if self.device_change_followups > 0 {
                        let step = FOLLOW_UPS.len() - self.device_change_followups as usize;
                        self.device_change_followups -= 1;
                        device::invalidate_hid_cache();
                        self.next = Instant::now() + Duration::from_millis(FOLLOW_UPS[step]);
                    } else {
                        self.presence_urgent = false;
                        self.hold_until = None;
                        self.next = Instant::now() + Duration::from_secs(60);
                    }
                }
                true
            }
            Some(Err(mpsc::TryRecvError::Disconnected)) => {
                self.pending = None;
                false
            }
            _ => false,
        }
    }

    fn do_job(&mut self, operation: impl FnOnce() -> Job + Send + 'static) {
        if self.demo || self.job.is_some() {
            return;
        }
        let (send, receive) = mpsc::channel();
        self.job = Some(receive);
        let controller = CONTROLLER.get().0 as isize;
        std::thread::spawn(move || {
            let _ = send.send(operation());
            notify_read_done(controller);
        });
    }

    fn check_updates(&mut self, manual: bool) {
        if self.demo || self.job.is_some() {
            return;
        }
        self.next_update = Instant::now() + UPDATE_EVERY;
        self.do_job(move || Job::Update(updater::check(), manual));
    }

    /// Installs the update found, which the user agreed to; its progress shows in a toast.
    fn install_update(&mut self) {
        let Some(release) = self.update.take() else { return };
        let preferences = self.preferences.to_json();
        let controller = CONTROLLER.get().0 as isize;
        let number = release.number().to_owned();
        PROGRESS_HIDDEN.set(false);
        UPDATE_STEP.lock().unwrap_or_else(|e| e.into_inner()).take();
        report_step(controller, &number, updater::Step::Download(0, None));
        self.do_job(move || {
            let step = |step| report_step(controller, &number, step);
            Job::Install(updater::install(&release, || backup::before_update(preferences), &step))
        });
    }

    fn finished_job(&mut self) -> Option<Job> {
        match self.job.as_ref()?.try_recv() {
            Ok(job) => {
                self.job = None;
                Some(job)
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                self.job = None;
                None
            }
            Err(mpsc::TryRecvError::Empty) => None,
        }
    }

    fn low_battery_notice(&mut self) -> Option<Notice> {
        let threshold = self.preferences.low_battery;
        let mut lines = Vec::new();
        let mut lowest = i32::MAX;
        for reading in &self.readings {
            if !reading.connected || reading.asleep {
                continue;
            }
            if reading.charging || reading.full || reading.percent > threshold {
                self.low_alerts.remove(&reading.key);
            } else if reading.percent >= 0
                && reading.percent <= threshold
                && self.preferences.strip_visible(&reading.key)
                && self.low_alerts.insert(reading.key.clone())
            {
                let name = self.preferences.display_name(&reading.key, &reading.name);
                lines.push(trf("{name}: battery at {level}%", &[("name", &name), ("level", &reading.percent.to_string())]));
                lowest = lowest.min(reading.percent);
            }
        }
        if lines.is_empty() {
            return None;
        }
        let light = crate::theme::is_light();
        Some(Notice::plain(
            gearbar::icons::battery_glyph(lowest, false),
            crate::theme::level_rgb(lowest, false, light).unwrap_or_else(crate::theme::critical_rgb),
            tr("Low battery"),
            lines,
        ))
    }
}

pub fn run(demo: bool, exit: bool, updated: bool) {
    unsafe {
        let Ok(mut mutex) = CreateMutexW(None, true, w!("Local\\GearBarMonitor")) else { return };
        let mut taken = GetLastError() == ERROR_ALREADY_EXISTS;
        // After an update the old program may need a moment to end.
        for _ in 0..100 {
            if !taken || !updated {
                break;
            }
            let _ = CloseHandle(mutex);
            std::thread::sleep(Duration::from_millis(100));
            let Ok(again) = CreateMutexW(None, true, w!("Local\\GearBarMonitor")) else { return };
            mutex = again;
            taken = GetLastError() == ERROR_ALREADY_EXISTS;
        }
        if taken {
            if let Ok(window) = FindWindowW(CLASS, None) {
                let _ = PostMessageW(Some(window), if exit { WM_CLOSE } else { WM_OPEN_MENU }, WPARAM(0), LPARAM(0));
            }
            let _ = CloseHandle(mutex);
            return;
        }
        if !exit {
            run_window(demo, updated);
        }
        let _ = CloseHandle(mutex);
    }
}

unsafe fn run_window(demo: bool, updated: bool) {
    unsafe {
        let Ok(instance) = GetModuleHandleW(None) else { return };
        let brand = crate::app_icon::load();
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance.into(),
            lpszClassName: CLASS,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hIcon: brand,
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return;
        }
        if RegisterClassW(&WNDCLASSW { lpszClassName: VIEW_CLASS, hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0), ..class }) == 0 {
            return;
        }
        let (readings, last_online) = if demo {
            let samples = [
                ("Wireless headset", DeviceKind::Headset, 24, false),
                ("Wireless mouse", DeviceKind::Mouse, 58, true),
                ("Wireless keyboard", DeviceKind::Keyboard, 91, false),
            ]
            .into_iter()
            .map(|(name, kind, percent, charging)| DeviceStatus {
                name: name.into(),
                key: name.into(),
                kind,
                percent,
                charging,
                ..Default::default()
            })
            .collect();
            (samples, Vec::new())
        } else {
            let (mut recalled, last_online) = crate::remembered::load();
            // Collapse cable/receiver aliases (ATK mouse vs Nearlink, Nova 4 paths, …)
            // so the menu never shows two checkmarks for one peripheral at startup.
            crate::compatible::collapse_duplicates(&mut recalled);
            (recalled, last_online)
        };
        STATE.with(|state| {
            *state.borrow_mut() = Some(State {
                readings,
                last_online,
                pending: None,
                next: Instant::now(),
                demo,
                preferences: Preferences::load(demo),
                misses: HashMap::new(),
                job: None,
                update: None,
                next_update: Instant::now() + Duration::from_secs(30),
                low_alerts: BTreeSet::new(),
                notified_update: None,
                presence_urgent: false,
                device_change_followups: 0,
                hold_until: None,
                poll_again: false,
                next_wake_check: Instant::now(),
                wake_poll: false,
                false_wakes: 0,
                receivers_pending: None,
                next_receiver_check: Instant::now(),
                mic_fix_pending: HashMap::new(),
                mic_fix_job: None,
                next_mic_check: Instant::now(),
                bt_online: BTreeSet::new(),
                lights: if demo { lighting::sample() } else { Vec::new() },
                lights_worker: None,
                lights_seq: 0,
                lights_quiet_until: Instant::now(),
            })
        });
        STATE.with(|state| {
            if let Some(state) = state.borrow().as_ref() {
                crate::theme::set_low_battery(state.preferences.low_battery);
            }
        });
        if !demo {
            let choice = STATE
                .with(|state| state.borrow().as_ref().map(|state| state.preferences.language.clone()).unwrap_or_else(|| "auto".into()));
            crate::i18n::set_language(&choice);
        }
        let Ok(window) = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            CLASS,
            w!("GearBar"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance.into()),
            None,
        ) else {
            return;
        };
        crate::app_icon::apply_to_window(window);
        CONTROLLER.set(window);
        crate::app_icon::apply_to_window(window);
        // The battery saver, for `follow_transparency`: a WM_POWERBROADCAST when it is switched.
        let _ = RegisterPowerSettingNotification(HANDLE(window.0), &GUID_POWER_SAVING_STATUS, DEVICE_NOTIFY_WINDOW_HANDLE);
        sync_tray_icon(window);
        STATE.with(|state| {
            if let Some(state) = state.borrow_mut().as_mut() {
                state.start_lights();
            }
        });
        SetTimer(Some(window), 1, 1000, None);
        SendMessageW(window, WM_TIMER, Some(WPARAM(1)), None);
        if !demo {
            std::thread::spawn(|| {
                std::thread::sleep(Duration::from_secs(60));
                updater::clean_up();
            });
        }
        if updated {
            show_notice(
                window,
                Notice::with(gearbar::icons::Icon::Check, tr("Update installed"), format!("GearBar {}", env!("CARGO_PKG_VERSION"))),
                6000,
            );
        }
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

unsafe extern "system" fn window_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match message {
            WM_INPUT => {
                if !crate::key_input::on_input(lparam) && crate::raw_wake::on_input(window, lparam) {
                    // The sleeping mouse moved: read now instead of at the next poll.
                    STATE.with(|state| {
                        if let Some(state) = state.borrow_mut().as_mut() {
                            state.wake_poll = true;
                            state.poll();
                        }
                    });
                }
                DefWindowProcW(window, message, wparam, lparam)
            }
            WM_TIMER if wparam.0 == DRAG_TIMER => {
                let phase = DRAG.with(|state| {
                    let mut state = state.borrow_mut();
                    let drag = state.as_mut()?;
                    drag.key.as_ref()?;
                    if drag.started.elapsed() < Duration::from_millis(450) {
                        return None;
                    }
                    drag.phase = Some(drag.phase.unwrap_or(0).wrapping_add(1));
                    drag.phase
                });
                if phase.is_some() {
                    repaint_taskbars();
                }
                LRESULT(0)
            }
            WM_TIMER if wparam.0 == NOTICE_TIMER => {
                close_notice(window);
                LRESULT(0)
            }
            WM_UPDATE_STEP => {
                let step = UPDATE_STEP.lock().unwrap_or_else(|e| e.into_inner()).clone();
                if let Some((number, step)) = step {
                    show_progress_notice(window, update_notice(&number, step));
                }
                LRESULT(0)
            }
            WM_NOTICE_ACTION => {
                if wparam.0 == NoticeAction::InstallUpdate as usize {
                    confirm_update();
                }
                LRESULT(0)
            }
            WM_TIMER if wparam.0 == DEVICE_CHANGE_TIMER => {
                let _ = KillTimer(Some(window), DEVICE_CHANGE_TIMER);
                STATE.with(|state| {
                    if let Some(state) = state.borrow_mut().as_mut() {
                        state.on_device_change();
                    }
                });
                LRESULT(0)
            }
            WM_POWERBROADCAST => {
                if wparam.0 as u32 == PBT_APMRESUMEAUTOMATIC {
                    let _ = SetTimer(Some(window), RESUME_TIMER, RESUME_MS, None);
                }
                follow_transparency(window);
                LRESULT(1)
            }
            WM_TIMER if wparam.0 == RESUME_TIMER => {
                let _ = KillTimer(Some(window), RESUME_TIMER);
                STATE.with(|state| {
                    if let Some(state) = state.borrow_mut().as_mut() {
                        state.scan_lights(Again::All);
                    }
                });
                LRESULT(0)
            }
            WM_DEVICECHANGE => {
                let event = wparam.0;
                if matches!(event, DBT_DEVICEARRIVAL | DBT_DEVICEREMOVECOMPLETE | DBT_DEVNODES_CHANGED) {
                    // Debounce the burst that accompanies the Windows connect/disconnect sound,
                    // then on_device_change runs follow-up polls for charging/dongle settle.
                    let _ = SetTimer(Some(window), DEVICE_CHANGE_TIMER, 200, None);
                }
                LRESULT(1)
            }
            WM_TIMER | WM_PLACEMENT | WM_READ_DONE => {
                if message == WM_TIMER && wparam.0 == POLL_TIMER {
                    let _ = KillTimer(Some(window), POLL_TIMER);
                }
                let was_busy = STATE.with(|state| state.borrow().as_ref().unwrap().job.is_some());
                let (readings, all, changed, lights, job, warning, due) = STATE.with(|state| {
                    let mut state = state.borrow_mut();
                    let state = state.as_mut().unwrap();
                    let changed = state.receive();
                    state.tell_battery();
                    if Instant::now() >= state.next {
                        state.poll();
                    }
                    state.check_wake();
                    state.check_receivers();
                    let mic_changed = state.check_mic_fix();
                    let lights = state.check_lights().then(|| state.lights.clone());
                    if state.preferences.update_check && Instant::now() >= state.next_update {
                        state.check_updates(false);
                    }
                    let warning = if changed { state.low_battery_notice() } else { None };
                    let due = (state.pending.is_none() && !state.demo)
                        .then(|| state.next.saturating_duration_since(Instant::now()))
                        .filter(|wait| *wait < Duration::from_secs(1));
                    (state.visible(), state.flyout_devices(), changed || mic_changed, lights, state.finished_job(), warning, due)
                });
                if let Some(wait) = due {
                    let _ = SetTimer(Some(CONTROLLER.get()), POLL_TIMER, (wait.as_millis() as u32).max(10), None);
                }
                sync_taskbars(&readings, changed);
                if let Some(lights) = lights {
                    show_lights(&lights);
                }
                if changed {
                    refresh_flyout();
                    // Keep open Battery history chips/series in sync with strip charging.
                    chart::refresh_names(&all);
                }
                if let Some(warning) = warning {
                    show_notice(window, warning, 8000);
                }
                if let Some(job) = job {
                    complete_job(window, job);
                }
                // The settings window greys its buttons while a job runs.
                if STATE.with(|state| state.borrow().as_ref().unwrap().job.is_some()) != was_busy {
                    crate::settings_window::refresh_if_open(flyout_settings_state());
                }
                LRESULT(0)
            }
            WM_RBUTTONUP | WM_OPEN_MENU => {
                // Same flyout as left-click (tray / strip / second-instance activate).
                if window == CONTROLLER.get() {
                    let mut point = POINT::default();
                    let _ = GetCursorPos(&mut point);
                    open_flyout_at(point);
                } else {
                    open_flyout(window);
                }
                LRESULT(0)
            }
            WM_TRAYICON => {
                let event = (lparam.0 as u32) & 0xffff;
                match event {
                    WM_LBUTTONUP | WM_RBUTTONUP | WM_CONTEXTMENU => {
                        let mut point = POINT::default();
                        let _ = GetCursorPos(&mut point);
                        open_flyout_at(point);
                    }
                    _ => {}
                }
                LRESULT(0)
            }
            WM_FLYOUT => {
                handle_flyout_action(window, wparam.0, lparam.0);
                LRESULT(0)
            }
            WM_SETTINGCHANGE => {
                // Taskbar light/dark follows SystemUsesLightTheme; ImmersiveColorSet fires on flip.
                RESAMPLE_UNTIL.set(Some(Instant::now() + Duration::from_secs(3)));
                repaint_taskbars();
                follow_transparency(window);
                LRESULT(0)
            }
            WM_LBUTTONDOWN if window != CONTROLLER.get() => {
                crate::hover_card::hide();
                start_drag(window, client_point(lparam));
                LRESULT(0)
            }
            WM_MOUSEMOVE if window != CONTROLLER.get() => {
                let point = client_point(lparam);
                drag_over(window, point);
                // While the card is up, it follows the pointer from one device to the next.
                if let Some(Some(shown)) = crate::hover_card::shown_key(window) {
                    let readings = STATE.with(|state| state.borrow().as_ref().map(State::visible).unwrap_or_default());
                    if let Some(index) = hit_device(window, point.x, &readings)
                        && readings[index].key != shown
                    {
                        show_hover_card(window, &readings, Some(point.x));
                    }
                }
                // Rest the pointer on the widget for the card with every level; leaving hides it.
                let mut track = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE | TME_HOVER,
                    hwndTrack: window,
                    dwHoverTime: HOVER_CARD_MS,
                };
                let _ = TrackMouseEvent(&mut track);
                LRESULT(0)
            }
            WM_MOUSEHOVER if window != CONTROLLER.get() => {
                let dragging = DRAG.with(|drag| drag.borrow().as_ref().is_some_and(|drag| drag.phase.is_some()));
                let taskbar = VIEWS.with(|views| views.borrow().iter().find(|view| view.window == window).map(|view| view.taskbar));
                if !dragging && !flyout::is_open() && taskbar.is_some() {
                    let readings = STATE.with(|state| state.borrow().as_ref().map(State::visible).unwrap_or_default());
                    show_hover_card(window, &readings, Some(client_point(lparam).x));
                }
                LRESULT(0)
            }
            WM_MOUSELEAVE if window != CONTROLLER.get() => {
                crate::hover_card::hide();
                LRESULT(0)
            }
            WM_LBUTTONUP | WM_CAPTURECHANGED if window != CONTROLLER.get() => {
                finish_drag(window);
                LRESULT(0)
            }
            WM_NCHITTEST if window != CONTROLLER.get() => LRESULT(HTCLIENT as isize),
            WM_MOUSEACTIVATE if window != CONTROLLER.get() => LRESULT(MA_NOACTIVATE as isize),
            // The session ends, and with it GearBar: there is no WM_DESTROY.
            WM_ENDSESSION if window == CONTROLLER.get() && wparam.0 != 0 => {
                stop_lights();
                LRESULT(0)
            }
            WM_DESTROY => {
                if crate::hover_card::shown_for(window) {
                    crate::hover_card::hide();
                }
                if CONTROLLER.get() == window {
                    remove_tray_icon(window);
                    close_notice(window);
                    stop_lights();
                    for view in VIEWS.with(|views| std::mem::take(&mut *views.borrow_mut())) {
                        view.destroy();
                    }
                    PostQuitMessage(0);
                }
                LRESULT(0)
            }
            _ => DefWindowProcW(window, message, wparam, lparam),
        }
    }
}

unsafe fn sync_taskbars(readings: &[DeviceStatus], changed: bool) {
    unsafe {
        let mut bars = Vec::new();
        if let Ok(bar) = FindWindowW(w!("Shell_TrayWnd"), None) {
            bars.push((bar, true));
        }
        let mut after = None;
        while let Ok(bar) = FindWindowExW(None, after, w!("Shell_SecondaryTrayWnd"), None) {
            bars.push((bar, false));
            after = Some(bar);
        }
        let (removed, active) = VIEWS.with(|views| {
            let mut views = views.borrow_mut();
            let mut removed = Vec::new();
            views.retain(|view| {
                if bars.contains(&(view.taskbar, view.primary)) && IsWindow(Some(view.window)).as_bool() {
                    true
                } else {
                    removed.push(*view);
                    false
                }
            });
            for (bar, primary) in bars {
                if views.iter().any(|view| view.taskbar == bar) {
                    continue;
                }
                if let Some(view) = View::create(bar, primary) {
                    views.push(view);
                }
            }
            (removed, views.clone())
        });
        for view in removed {
            view.destroy();
        }
        for view in active {
            place(view, readings, changed);
        }
    }
}

unsafe fn place(view: View, readings: &[DeviceStatus], changed: bool) {
    unsafe {
        let anchor = (|| {
            let bar = view.taskbar;
            if readings.is_empty() || !IsWindowVisible(bar).as_bool() {
                return None;
            }
            let display = monitor_name(bar)?;
            let current = current_displays();
            let placement = STATE.with(|state| state.borrow().as_ref().unwrap().preferences.placement_among(&display, &current));
            if !STATE.with(|state| state.borrow().as_ref().unwrap().preferences.widget) || !placement.shows() {
                return None;
            }
            let (mut bar_bounds, mut tray_bounds) = (RECT::default(), RECT::default());
            GetWindowRect(bar, &mut bar_bounds).ok()?;
            let height = bar_bounds.bottom - bar_bounds.top;
            let scale = dpi::effective_for_window(bar);
            let notify = CONTROLLER.get();
            let shown = IsWindowVisible(view.window).as_bool();
            let thickness = bar_bounds.right - bar_bounds.left;
            if height > thickness {
                // Vertical taskbar (left/right edge): stack rows just above the notification area.
                if !(24..200).contains(&thickness) {
                    return None;
                }
                let total = strip::cell_height(scale) * readings.len().min(strip::CAPACITY) as i32;
                let edge = match tray_probe::tray_left(bar, bar_bounds, notify, WM_PLACEMENT) {
                    tray_probe::TrayEdge::Known(edge) => edge,
                    tray_probe::TrayEdge::Pending => return None,
                    // Estimate: clock + a few icons near the bottom end.
                    tray_probe::TrayEdge::Unknown => bar_bounds.bottom - strip::scaled(220, scale),
                };
                let y = edge - total - strip::scaled(4, scale);
                if y <= bar_bounds.top + height / 3 {
                    return None;
                }
                return Some((
                    POINT { x: bar_bounds.left, y },
                    POINT { x: 0, y: y - bar_bounds.top },
                    SIZE { cx: thickness, cy: total },
                    scale,
                    true,
                ));
            }
            let width: i32 = readings.iter().map(|reading| strip::cell_width(reading, scale)).sum();
            if !(24..110).contains(&height) {
                return None;
            }
            if placement.is_left() {
                let start = tray_probe::left_content_end(bar, bar_bounds, notify, WM_PLACEMENT)?;
                let gap = strip::scaled(8, scale);
                let x = start + gap;
                // Stay on the left half so a left strip does not drift into the tray zone.
                if x + width >= bar_bounds.left + (2 * (bar_bounds.right - bar_bounds.left)) / 3 {
                    return None;
                }
                let room = tray_probe::room(bar, bar_bounds, x, x + width, notify, WM_PLACEMENT, Duration::from_secs(2), shown);
                (room != Some(false)).then_some((
                    POINT { x, y: bar_bounds.top },
                    POINT { x: x - bar_bounds.left, y: 0 },
                    SIZE { cx: width, cy: height },
                    scale,
                    false,
                ))
            } else {
                let fallback = [w!("TrayNotifyWnd"), w!("ClockButton")].into_iter().find_map(|class| {
                    let child = FindWindowExW(Some(bar), None, class, None).ok()?;
                    GetWindowRect(child, &mut tray_bounds).ok()?;
                    (tray_bounds.left > bar_bounds.left && tray_bounds.left < bar_bounds.right).then_some(tray_bounds.left)
                });
                let edge = match tray_probe::tray_left(bar, bar_bounds, notify, WM_PLACEMENT) {
                    tray_probe::TrayEdge::Known(edge) => fallback.map_or(edge, |safe| edge.min(safe)),
                    _ => fallback?,
                };
                // Primary taskbar: the strip overlaps the tray by its cell padding beyond 6 px, so
                // the space from the last battery to the hidden-icons chevron matches the space
                // between the tray icons (19 px at 100 %, measured on Windows 11).
                let gap = if view.primary { strip::scaled(strip::FLUENT_PAD - 6, scale) } else { -strip::scaled(5, scale) };
                let x = edge - width + gap;
                if x <= bar_bounds.left + (bar_bounds.right - bar_bounds.left) / 3 {
                    return None;
                }
                let room = tray_probe::room(bar, bar_bounds, x, edge, notify, WM_PLACEMENT, Duration::from_secs(2), shown);
                (room != Some(false)).then_some((
                    POINT { x, y: bar_bounds.top },
                    POINT { x: x - bar_bounds.left, y: 0 },
                    SIZE { cx: width, cy: height },
                    scale,
                    false,
                ))
            }
        })();
        if let Some((position, local, size, dpi, vertical)) = anchor {
            let mut old = RECT::default();
            let same_bounds = GetWindowRect(view.window, &mut old).is_ok()
                && old.left == position.x
                && old.top == position.y
                && old.right == position.x + size.cx
                && old.bottom == position.y + size.cy;
            let strip_screen = RECT { left: position.x, top: position.y, right: position.x + size.cx, bottom: position.y + size.cy };
            // Ink (light or dark glyphs): right away from Windows' theme (SystemUsesLightTheme, set
            // the moment the user switches), refined once by sampling the taskbar beside the strip
            // for translucent / recoloured taskbars. Sampling reads screen pixels (DWM hands a frame
            // back from the GPU), so it happens only when needed: for a strip that has no sample yet,
            // once it stands in place (before that the samples could land on its own glyphs), and
            // not while the taskbar still fades to a new theme (WM_SETTINGCHANGE); otherwise the
            // last choice is kept.
            let in_place = same_bounds || !IsWindowVisible(view.window).as_bool();
            let settling = RESAMPLE_UNTIL.get().is_some_and(|until| Instant::now() < until);
            let (dark_glyphs, sampled) = if settling {
                (strip::system_uses_light_theme(), false)
            } else if !view.sampled && in_place {
                (strip::dark_glyphs_for_taskbar(view.taskbar, strip_screen), true)
            } else if !view.sampled {
                (if view.ever_drawn { view.dark_glyphs } else { strip::system_uses_light_theme() }, false)
            } else if !same_bounds {
                (view.dark_glyphs, false)
            } else {
                (view.dark_glyphs, true)
            };
            // `place` gets a Copy of View — write the ink choice back so theme flips repaint.
            let contrast_changed = VIEWS.with(|views| {
                let mut views = views.borrow_mut();
                if let Some(slot) = views.iter_mut().find(|slot| slot.window == view.window) {
                    let flipped = slot.dark_glyphs != dark_glyphs;
                    slot.dark_glyphs = dark_glyphs;
                    slot.sampled = sampled;
                    slot.ever_drawn = true;
                    flipped
                } else {
                    true
                }
            });
            if changed || contrast_changed || !same_bounds || !IsWindowVisible(view.window).as_bool() {
                if !same_bounds {
                    let _ = SetWindowPos(view.window, Some(HWND_TOP), local.x, local.y, size.cx, size.cy, SWP_NOACTIVATE);
                }
                let drag_paint = DRAG.with(|drag| {
                    let drag = drag.borrow();
                    let drag = drag.as_ref()?;
                    let phase = drag.phase?;
                    Some(strip::DragPaint { key: drag.key.clone()?, cursor_x: drag.cursor.x, grab_dx: drag.grab_dx, phase })
                });
                let dragging = drag_paint.is_some();
                if strip::render(view.window, size, dpi, readings, drag_paint.as_ref(), dark_glyphs, vertical) {
                    let _ = ShowWindow(view.window, SW_SHOWNOACTIVATE);
                    if !dragging && crate::hover_card::shown_for(view.window) {
                        show_hover_card(view.window, readings, None);
                    }
                    if !dragging && let Some(path) = std::env::var_os("GEARBAR_WIDGET_LOG") {
                        use std::io::Write;
                        if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
                            let sample = POINT { x: position.x + strip::scaled(29, dpi), y: position.y + size.cy / 2 };
                            let clickable = WindowFromPoint(sample) == view.window;
                            let _ = writeln!(
                                file,
                                "{}: {} devices; x={}, y={}, width={}, height={}; visible={}; click target={clickable}",
                                if view.primary { "Primary" } else { "Secondary" },
                                readings.len(),
                                position.x,
                                position.y,
                                size.cx,
                                size.cy,
                                IsWindowVisible(view.window).as_bool()
                            );
                        }
                    }
                } else {
                    view.hide();
                }
            }
        } else {
            view.hide();
        }
    }
}

fn client_point(lparam: LPARAM) -> POINT {
    POINT { x: i32::from(lparam.0 as i16), y: i32::from((lparam.0 >> 16) as i16) }
}

/// Shows (or refreshes) the hover card of the strip `window`: for the device under the client x
/// `x`, or with `x` None for the device the card already shows. On a vertical strip, where cells
/// are not told apart by x, the card lists every device.
fn show_hover_card(window: HWND, readings: &[DeviceStatus], x: Option<i32>) {
    let Some(taskbar) = VIEWS.with(|views| views.borrow().iter().find(|view| view.window == window).map(|view| view.taskbar)) else {
        return;
    };
    let mut strip = RECT::default();
    if unsafe { GetWindowRect(window, &mut strip) }.is_err() {
        return;
    }
    if strip_vertical(window) {
        crate::hover_card::show(window, taskbar, readings, strip, None);
        return;
    }
    let index = match x {
        Some(x) => hit_device(window, x, readings),
        None => crate::hover_card::shown_key(window).flatten().and_then(|key| readings.iter().position(|reading| reading.key == key)),
    };
    let Some(index) = index else {
        // The device left the strip, or the pointer rests between cells: nothing to describe.
        if x.is_none() {
            crate::hover_card::hide();
        }
        return;
    };
    let reading = &readings[index];
    let left = strip.left + cell_left(window, &reading.key, readings);
    let cell = RECT { left, right: left + strip::cell_width(reading, dpi::effective_for_window(window)), ..strip };
    crate::hover_card::show(window, taskbar, std::slice::from_ref(reading), cell, Some(reading.key.clone()));
}

fn hit_device(window: HWND, x: i32, readings: &[DeviceStatus]) -> Option<usize> {
    let dpi = dpi::effective_for_window(window);
    if x < 0 || strip_vertical(window) {
        return None;
    }
    let mut right = 0;
    readings.iter().position(|reading| {
        right += strip::cell_width(reading, dpi);
        x < right
    })
}

fn cell_left(window: HWND, key: &str, readings: &[DeviceStatus]) -> i32 {
    let dpi = dpi::effective_for_window(window);
    let mut left = 0;
    for reading in readings {
        if reading.key == key {
            return left;
        }
        left += strip::cell_width(reading, dpi);
    }
    left
}

fn start_drag(window: HWND, point: POINT) {
    let (key, grab_dx) = STATE.with(|state| {
        let readings = state.borrow().as_ref().unwrap().visible();
        if readings.len() < 2 {
            return (None, 0);
        }
        let Some(index) = hit_device(window, point.x, &readings) else { return (None, 0) };
        let key = readings[index].key.clone();
        let grab_dx = point.x - cell_left(window, &key, &readings);
        (Some(key), grab_dx.max(0))
    });
    DRAG.with(|drag| {
        *drag.borrow_mut() =
            Some(Drag { capture: window, key, started: Instant::now(), phase: None, origin: point, cursor: point, grab_dx })
    });
    unsafe {
        SetCapture(window);
        SetTimer(Some(CONTROLLER.get()), DRAG_TIMER, 80, None);
    }
}

fn drag_over(window: HWND, point: POINT) {
    let key = DRAG.with(|state| {
        let mut state = state.borrow_mut();
        let drag = state.as_mut().filter(|drag| drag.capture == window)?;
        drag.cursor = point;
        if drag.phase.is_none() {
            let dx = (point.x - drag.origin.x).abs();
            let dy = (point.y - drag.origin.y).abs();
            if drag.key.is_some() && (dx >= 6 || dy >= 6 || drag.started.elapsed() >= Duration::from_millis(450)) {
                drag.phase = Some(0);
            }
        }
        drag.phase.and(drag.key.clone())
    });
    let Some(key) = key else { return };
    let moved = STATE.with(|state| {
        let mut state = state.borrow_mut();
        let state = state.as_mut().unwrap();
        let readings = state.visible();
        let Some(from) = readings.iter().position(|reading| reading.key == key) else { return false };
        let Some(to) = hit_device(window, point.x, &readings) else { return false };
        if from == to {
            return false;
        }
        let mut order: Vec<_> = readings.iter().map(|reading| reading.key.clone()).collect();
        let moved = order.remove(from);
        order.insert(to, moved);
        order.extend(state.preferences.order.iter().filter(|key| !readings.iter().any(|reading| &reading.key == *key)).cloned());
        state.preferences.order = order;
        true
    });
    // Always repaint while dragging so the floating chip tracks the cursor.
    let _ = moved;
    repaint_taskbars();
}

fn finish_drag(window: HWND) {
    let drag = DRAG.with(|state| {
        let mut state = state.borrow_mut();
        if state.as_ref().is_some_and(|drag| drag.capture == window) { state.take() } else { None }
    });
    let Some(drag) = drag else { return };
    unsafe {
        let _ = KillTimer(Some(CONTROLLER.get()), DRAG_TIMER);
        let _ = ReleaseCapture();
    }
    if drag.phase.is_some() {
        STATE.with(|state| {
            let state = state.borrow();
            if let Some(state) = state.as_ref()
                && !state.demo
            {
                state.preferences.save();
            }
        });
        repaint_taskbars();
    } else {
        open_flyout(window);
    }
}

fn open_flyout(anchor_window: HWND) {
    let mut rect = RECT::default();
    unsafe {
        let _ = GetWindowRect(anchor_window, &mut rect);
    }
    let open_right = VIEWS.with(|views| {
        views
            .borrow()
            .iter()
            .find(|view| view.window == anchor_window)
            .and_then(|view| {
                let display = monitor_name(view.taskbar)?;
                let current = current_displays();
                Some(STATE.with(|state| state.borrow().as_ref().unwrap().preferences.placement_among(&display, &current).is_left()))
            })
            .unwrap_or(false)
    });
    // Vertical taskbar: open beside the bar, toward the screen centre, bottom aligned with the strip.
    let vertical_side = VIEWS.with(|views| {
        let views = views.borrow();
        let view = views.iter().find(|view| view.window == anchor_window)?;
        if !bar_vertical(view.taskbar) {
            return None;
        }
        let monitor = unsafe { MonitorFromWindow(view.taskbar, MONITOR_DEFAULTTONEAREST) };
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
            return None;
        }
        Some(rect.left - info.rcMonitor.left < info.rcMonitor.right - rect.right)
    });
    if let Some(bar_on_left) = vertical_side {
        let x = if bar_on_left { rect.right + strip::scaled(48, dpi::effective_for_window(anchor_window)) } else { rect.left };
        open_flyout_at_with_side(POINT { x, y: rect.bottom }, Some(bar_on_left));
        return;
    }
    // Left strip → menus grow right from the strip's left edge; right strip → grow left.
    let anchor = if open_right { POINT { x: rect.left, y: rect.top } } else { POINT { x: rect.right, y: rect.top } };
    open_flyout_at_with_side(anchor, Some(open_right));
}

fn flyout_settings_state() -> flyout::SettingsState {
    STATE.with(|state| {
        let state = state.borrow();
        let state = state.as_ref().unwrap();
        let current = current_displays();
        let mut names = current.clone();
        if let Some(map) = &state.preferences.placements {
            names.extend(map.keys().cloned());
        }
        let monitors: Vec<_> = ordered_displays(names)
            .into_iter()
            .map(|(id, label)| {
                let placement = state.preferences.placement_among(&id, &current);
                let connected = current.contains(&id);
                flyout::MonitorChoice { label, id, placement, connected }
            })
            .collect();
        // Fallback when not opening from a specific strip (tray icon / refresh).
        let cascade_open_right = monitors
            .iter()
            .find(|m| m.connected && m.placement.shows())
            .map(|m| m.placement.is_left())
            .unwrap_or_else(|| state.preferences.default_placement.is_left());
        flyout::SettingsState {
            widget: state.preferences.widget,
            startup: state.preferences.startup,
            light: state.preferences.light,
            strip_style: state.preferences.strip_style,
            low_battery: state.preferences.low_battery,
            keep_last: state.preferences.keep_last,
            show_offline: state.preferences.show_offline,
            language: state.preferences.language.clone(),
            monitors,
            cascade_open_right,
            update_ready: state.update.is_some() && state.job.is_none(),
            busy: state.job.is_some(),
            custom_icons: state.preferences.icons.keys().cloned().collect(),
            expanded: state.preferences.expanded.clone(),
            offline_open: state.preferences.offline_open,
            lights_open: state.preferences.lights_open,
            bt_sound_fix: state.preferences.bt_sound_fix,
            lighting: state.preferences.lighting,
            update_check: state.preferences.update_check,
            backup: !state.demo,
        }
    })
}

/// "Transparency effects" or the battery saver may have been switched: open windows follow.
fn follow_transparency(window: HWND) {
    if window != CONTROLLER.get() {
        return;
    }
    let translucent = crate::acrylic::wanted();
    crate::acrylic::forget_settings();
    if translucent != crate::acrylic::wanted() {
        flyout::on_theme_changed();
        chart::repaint_if_open();
        refresh_flyout();
    }
}

/// Has the light effects GearBar draws end in good order (see `State::stop_lights`).
fn stop_lights() {
    STATE.with(|state| {
        if let Ok(mut state) = state.try_borrow_mut()
            && let Some(state) = state.as_mut()
        {
            state.stop_lights();
        }
    });
}

/// Shows the lights after their control was switched on or off: without it none, and their window
/// closes.
fn show_lighting_switched() {
    let (on, lights) = STATE.with(|state| {
        let state = state.borrow();
        let state = state.as_ref().unwrap();
        (state.preferences.lighting, state.lights.clone())
    });
    if !on && crate::lighting_window::is_open() {
        crate::lighting_window::close();
    }
    show_lights(&lights);
}

/// Hands the lights to the windows that show them, and listens to the keyboard while one shows the
/// presses.
fn show_lights(lights: &[lighting::Light]) {
    crate::key_input::sync(CONTROLLER.get(), lights);
    flyout::set_lights(lights);
    crate::lighting_window::set_lights(lights);
}

fn refresh_flyout() {
    let (readings, hidden, low) = STATE.with(|state| {
        let state = state.borrow();
        let state = state.as_ref().unwrap();
        (state.flyout_devices(), state.preferences.hidden.clone(), state.preferences.low_battery)
    });
    flyout::refresh_if_open(&readings, &hidden, low, flyout_settings_state());
    crate::settings_window::refresh_if_open(flyout_settings_state());
    crate::lighting_window::refresh_if_open();
}

fn open_flyout_at(anchor: POINT) {
    open_flyout_at_with_side(anchor, None);
}

fn open_flyout_at_with_side(anchor: POINT, cascade_open_right: Option<bool>) {
    let (readings, hidden, low_battery) = STATE.with(|state| {
        let state = state.borrow();
        let state = state.as_ref().unwrap();
        (state.flyout_devices(), state.preferences.hidden.clone(), state.preferences.low_battery)
    });
    // Shown as last known; a look around for lights runs meanwhile.
    let lights = STATE.with(|state| {
        let mut state = state.borrow_mut();
        let state = state.as_mut().unwrap();
        state.scan_lights(Again::No);
        state.lights.clone()
    });
    show_lights(&lights);
    let mut settings = flyout_settings_state();
    if let Some(open_right) = cascade_open_right {
        settings.cascade_open_right = open_right;
    }
    let controller = CONTROLLER.get();
    let controller_raw = controller.0 as isize;
    let (send, receive) = mpsc::channel();
    flyout::toggle(controller, anchor, &readings, &hidden, low_battery, settings, send);
    std::thread::spawn(move || {
        while let Ok(action) = receive.recv() {
            let (code, extra) = action_message(action);
            unsafe {
                let _ = PostMessageW(Some(HWND(controller_raw as *mut _)), WM_FLYOUT, WPARAM(code), LPARAM(extra));
            }
        }
    });
}

/// WM_FLYOUT code and argument for a flyout / settings-window action (payloads that do not fit
/// travel through the FLYOUT_* slots).
fn action_message(action: flyout::Action) -> (usize, isize) {
    match action {
        flyout::Action::Refresh => (1, 0),
        flyout::Action::SetupDevice => (2, 0),
        flyout::Action::CycleLowBattery => (3, 0),
        flyout::Action::ToggleStartup => (4, 0),
        flyout::Action::ToggleWidget => (5, 0),
        flyout::Action::SetMonitorPlacement { index, place } => {
            let place_code = match place {
                crate::preferences::DisplayPlacement::Left => 0,
                crate::preferences::DisplayPlacement::Right => 1,
                crate::preferences::DisplayPlacement::Off => 2,
            };
            (6, (index as isize) | ((place_code as isize) << 16))
        }
        flyout::Action::ToggleVisibility(key) => {
            if let Ok(mut slot) = FLYOUT_TOGGLE_KEY.lock() {
                *slot = Some(key);
            }
            (8, 0)
        }
        flyout::Action::RenameDevice { key, name } => {
            if let Ok(mut slot) = FLYOUT_RENAME.lock() {
                *slot = Some((key, name));
            }
            (9, 0)
        }
        flyout::Action::SetDeviceIcon { key, icon } => {
            if let Ok(mut slot) = FLYOUT_ICON.lock() {
                *slot = Some((key, icon));
            }
            (22, 0)
        }
        flyout::Action::Reorder(order) => {
            if let Ok(mut slot) = FLYOUT_REORDER.lock() {
                *slot = Some(order);
            }
            (10, 0)
        }
        flyout::Action::CopyDeviceReport => (11, 0),
        flyout::Action::CheckUpdates => (12, 0),
        flyout::Action::Exit => (13, 0),
        flyout::Action::ToggleLight => (14, 0),
        flyout::Action::ToggleOffline => (16, 0),
        flyout::Action::SetLanguage { index } => (15, index as isize),
        flyout::Action::SetStripStyle(style) => (18, style as isize),
        flyout::Action::SetLowBattery(value) => (19, value as isize),
        flyout::Action::SetKeepLast(value) => (21, value as isize),
        flyout::Action::OpenSettings => (20, 0),
        flyout::Action::ToggleLighting => (34, 0),
        flyout::Action::SetOfflineOpen(open) => (23, open as isize),
        flyout::Action::SetLightsOpen(open) => (33, open as isize),
        flyout::Action::SetExpanded { key, open } => {
            if let Ok(mut slot) = FLYOUT_EXPANDED.lock() {
                *slot = Some((key, open));
            }
            (24, 0)
        }
        flyout::Action::ToggleBluetoothSoundFix => (25, 0),
        flyout::Action::ToggleLightingControl => (35, 0),
        flyout::Action::SetMicAllowed { key, allowed } => {
            if let Ok(mut slot) = FLYOUT_MIC.lock() {
                *slot = Some((key, allowed));
            }
            (26, 0)
        }
        flyout::Action::SetLights { looks, settled } => {
            if let Ok(mut slot) = FLYOUT_LIGHTS.lock() {
                slot.0.extend(looks);
                slot.1 |= settled;
            }
            (27, 0)
        }
        flyout::Action::ToggleUpdateCheck => (28, 0),
        flyout::Action::SaveBackup => (30, 0),
        flyout::Action::RestoreBackup => (31, 0),
        flyout::Action::OpenBackups => (32, 0),
    }
}

/// Queue an action for the controller window (settings window runs on the UI thread too).
pub fn send_action(action: flyout::Action) {
    let (code, extra) = action_message(action);
    unsafe {
        let _ = PostMessageW(Some(CONTROLLER.get()), WM_FLYOUT, WPARAM(code), LPARAM(extra));
    }
}

fn handle_flyout_action(window: HWND, code: usize, extra: isize) {
    match code {
        1 => STATE.with(|state| {
            let mut state = state.borrow_mut();
            let state = state.as_mut().unwrap();
            state.scan_lights(Again::No);
            state.poll();
        }),
        27 => {
            let (looks, settled) = FLYOUT_LIGHTS.lock().map(|mut slot| std::mem::take(&mut *slot)).unwrap_or_default();
            if !looks.is_empty() {
                show_lights(&STATE.with(|state| {
                    let mut state = state.borrow_mut();
                    let state = state.as_mut().unwrap();
                    state.set_lights(looks, settled);
                    state.lights.clone()
                }));
            }
        }
        2 => {
            if let Some(message) = flyout::run_setup_wizard(window) {
                notice(window, &message);
                STATE.with(|state| state.borrow_mut().as_mut().unwrap().poll());
            }
        }
        3 => {
            STATE.with(|state| {
                let mut state = state.borrow_mut();
                let state = state.as_mut().unwrap();
                state.preferences.cycle_low_battery();
                crate::theme::set_low_battery(state.preferences.low_battery);
                if !state.demo {
                    state.preferences.save();
                }
            });
            repaint_taskbars();
            refresh_flyout();
        }
        4 => {
            let ok = STATE.with(|state| {
                let mut state = state.borrow_mut();
                let state = state.as_mut().unwrap();
                let ok = state.preferences.toggle_startup();
                if ok && !state.demo {
                    state.preferences.save();
                }
                ok
            });
            if ok {
                refresh_flyout();
            } else {
                show_notice(window, Notice::warning(tr("Could not change Windows startup.")), 6000);
            }
        }
        5 => {
            let readings = STATE.with(|state| {
                let mut state = state.borrow_mut();
                let state = state.as_mut().unwrap();
                state.preferences.widget = !state.preferences.widget;
                if !state.demo {
                    state.preferences.save();
                }
                state.visible()
            });
            unsafe {
                sync_taskbars(&readings, true);
                sync_tray_icon(CONTROLLER.get());
            }
            refresh_flyout();
        }
        14 => {
            STATE.with(|state| {
                let mut state = state.borrow_mut();
                let state = state.as_mut().unwrap();
                state.preferences.toggle_light();
                if !state.demo {
                    state.preferences.save();
                }
            });
            flyout::on_theme_changed();
            chart::repaint_if_open();
            refresh_flyout();
        }
        18 => {
            let readings = STATE.with(|state| {
                let mut state = state.borrow_mut();
                let state = state.as_mut().unwrap();
                state.preferences.strip_style = extra as u8;
                strip::set_style(extra as u8);
                if !state.demo {
                    state.preferences.save();
                }
                state.visible()
            });
            unsafe {
                sync_taskbars(&readings, true);
            }
            refresh_flyout();
        }
        19 => {
            STATE.with(|state| {
                let mut state = state.borrow_mut();
                let state = state.as_mut().unwrap();
                state.preferences.set_low_battery(extra as i32);
                crate::theme::set_low_battery(state.preferences.low_battery);
                if !state.demo {
                    state.preferences.save();
                }
            });
            repaint_taskbars();
            refresh_flyout();
        }
        21 => {
            let readings = STATE.with(|state| {
                let mut state = state.borrow_mut();
                let state = state.as_mut().unwrap();
                state.preferences.set_keep_last(extra as u8);
                if !state.demo {
                    state.preferences.save();
                }
                state.visible()
            });
            unsafe {
                sync_taskbars(&readings, true);
            }
            refresh_flyout();
        }
        20 => {
            flyout::close();
            crate::settings_window::open(flyout_settings_state());
        }
        34 => {
            if crate::lighting_window::is_open() {
                crate::lighting_window::close();
                refresh_flyout();
            } else {
                flyout::close();
                let lights = STATE.with(|state| {
                    let mut state = state.borrow_mut();
                    let state = state.as_mut().unwrap();
                    state.scan_lights(Again::No);
                    state.lights.clone()
                });
                crate::lighting_window::open(&lights);
            }
        }
        16 => {
            STATE.with(|state| {
                let mut state = state.borrow_mut();
                let state = state.as_mut().unwrap();
                state.preferences.show_offline = !state.preferences.show_offline;
                if !state.demo {
                    state.preferences.save();
                }
            });
            repaint_taskbars();
            refresh_flyout();
        }
        15 => {
            let index = extra as usize;
            let choice = crate::i18n::language_menu_choices().get(index).map(|(code, _)| code.clone());
            if let Some(choice) = choice {
                let readings = STATE.with(|state| {
                    let mut state = state.borrow_mut();
                    let state = state.as_mut().unwrap();
                    state.preferences.language = choice;
                    crate::i18n::set_language(&state.preferences.language);
                    if !state.demo {
                        state.preferences.save();
                    }
                    state.visible()
                });
                unsafe {
                    sync_taskbars(&readings, true);
                    sync_tray_icon(CONTROLLER.get());
                }
                chart::repaint_if_open();
                refresh_flyout();
            }
        }
        6 => {
            let index = (extra & 0xffff) as usize;
            let place = match (extra >> 16) & 0xff {
                0 => crate::preferences::DisplayPlacement::Left,
                1 => crate::preferences::DisplayPlacement::Right,
                _ => crate::preferences::DisplayPlacement::Off,
            };
            let settings = flyout_settings_state();
            let id = settings.monitors.get(index).map(|m| m.id.clone());
            let known: Vec<String> = settings.monitors.iter().map(|m| m.id.clone()).collect();
            if let Some(display) = id {
                let readings = STATE.with(|state| {
                    let mut state = state.borrow_mut();
                    let state = state.as_mut().unwrap();
                    state.preferences.set_placement(&display, place, &known);
                    if !state.demo {
                        state.preferences.save();
                    }
                    state.visible()
                });
                unsafe {
                    sync_taskbars(&readings, true);
                }
                refresh_flyout();
            }
        }
        8 => {
            let key = FLYOUT_TOGGLE_KEY.lock().ok().and_then(|mut slot| slot.take());
            if let Some(key) = key {
                let readings = STATE.with(|state| {
                    let mut state = state.borrow_mut();
                    let state = state.as_mut().unwrap();
                    state.preferences.toggle_strip_visible(&key);
                    if !state.demo {
                        state.preferences.save();
                    }
                    state.visible()
                });
                unsafe {
                    sync_taskbars(&readings, true);
                    sync_tray_icon(CONTROLLER.get());
                }
                refresh_flyout();
            }
        }
        9 => {
            let rename = FLYOUT_RENAME.lock().ok().and_then(|mut slot| slot.take());
            if let Some((key, name)) = rename {
                let (strip, all) = STATE.with(|state| {
                    let mut state = state.borrow_mut();
                    let state = state.as_mut().unwrap();
                    state.preferences.set_custom_name(&key, &name);
                    if !state.demo {
                        state.preferences.save();
                    }
                    (state.visible(), state.flyout_devices())
                });
                unsafe {
                    sync_taskbars(&strip, true);
                    sync_tray_icon(CONTROLLER.get());
                }
                refresh_flyout();
                chart::refresh_names(&all);
            }
        }
        23 | 33 => {
            STATE.with(|state| {
                let mut state = state.borrow_mut();
                let state = state.as_mut().unwrap();
                let preferences = &mut state.preferences;
                let open = if code == 23 { &mut preferences.offline_open } else { &mut preferences.lights_open };
                *open = extra != 0;
                if !state.demo {
                    state.preferences.save();
                }
            });
        }
        35 => {
            STATE.with(|state| {
                let mut state = state.borrow_mut();
                let state = state.as_mut().unwrap();
                state.preferences.lighting = !state.preferences.lighting;
                if !state.demo {
                    state.preferences.save();
                }
                state.follow_lighting();
            });
            show_lighting_switched();
            refresh_flyout();
        }
        28 => {
            STATE.with(|state| {
                let mut state = state.borrow_mut();
                let state = state.as_mut().unwrap();
                let preferences = &mut state.preferences;
                preferences.update_check = !preferences.update_check;
                if !state.demo {
                    state.preferences.save();
                }
            });
            refresh_flyout();
        }
        25 => {
            STATE.with(|state| {
                let mut state = state.borrow_mut();
                let state = state.as_mut().unwrap();
                state.preferences.bt_sound_fix = !state.preferences.bt_sound_fix;
                if !state.demo {
                    state.preferences.save();
                }
                state.on_sound_fix_changed();
            });
            refresh_flyout();
        }
        26 => {
            if let Some((key, allowed)) = FLYOUT_MIC.lock().ok().and_then(|mut slot| slot.take()) {
                STATE.with(|state| {
                    let mut state = state.borrow_mut();
                    let state = state.as_mut().unwrap();
                    // Allowed by hand: the fix leaves it be from now on. Not allowed by hand: the
                    // user's own choice, so switching the fix off does not allow it again.
                    state.preferences.mic_blocked.remove(&key);
                    state.mic_fix_pending.remove(&key);
                    if allowed {
                        state.preferences.mic_allowed.insert(key);
                    } else {
                        state.preferences.mic_allowed.remove(&key);
                    }
                    if !state.demo {
                        state.preferences.save();
                    }
                });
            }
        }
        24 => {
            if let Some((key, open)) = FLYOUT_EXPANDED.lock().ok().and_then(|mut slot| slot.take()) {
                STATE.with(|state| {
                    let mut state = state.borrow_mut();
                    let state = state.as_mut().unwrap();
                    if open {
                        state.preferences.expanded.insert(key);
                    } else {
                        state.preferences.expanded.remove(&key);
                    }
                    if !state.demo {
                        state.preferences.save();
                    }
                });
            }
        }
        22 => {
            let picked = FLYOUT_ICON.lock().ok().and_then(|mut slot| slot.take());
            if let Some((key, icon)) = picked {
                let (strip, all) = STATE.with(|state| {
                    let mut state = state.borrow_mut();
                    let state = state.as_mut().unwrap();
                    state.preferences.set_custom_icon(&key, icon.as_deref());
                    if !state.demo {
                        state.preferences.save();
                    }
                    (state.visible(), state.flyout_devices())
                });
                unsafe {
                    sync_taskbars(&strip, true);
                    sync_tray_icon(CONTROLLER.get());
                }
                refresh_flyout();
                chart::refresh_names(&all);
            }
        }
        10 => {
            let order = FLYOUT_REORDER.lock().ok().and_then(|mut slot| slot.take());
            if let Some(mut order) = order {
                let readings = STATE.with(|state| {
                    let mut state = state.borrow_mut();
                    let state = state.as_mut().unwrap();
                    // Keep preference keys for devices not currently listed in the flyout.
                    let extras: Vec<_> = state.preferences.order.iter().filter(|key| !order.iter().any(|k| k == *key)).cloned().collect();
                    order.extend(extras);
                    state.preferences.order = order;
                    if !state.demo {
                        state.preferences.save();
                    }
                    state.visible()
                });
                unsafe {
                    sync_taskbars(&readings, true);
                    sync_tray_icon(CONTROLLER.get());
                }
                refresh_flyout();
            }
        }
        11 => {
            // Listen-only capture can take ~10 s — show a wait toast immediately so users know to wait.
            show_notice(window, Notice::info(tr("Device report is being copied, please wait a few seconds.")), 0);
            STATE.with(|state| {
                let mut state = state.borrow_mut();
                let state = state.as_mut().unwrap();
                let readings = state.readings.clone();
                state.do_job(move || Job::Report(support::device_report(readings)));
            });
            // Its buttons rest while a job runs.
            crate::settings_window::refresh_if_open(flyout_settings_state());
        }
        12 => {
            let can_install = STATE.with(|state| {
                let state = state.borrow();
                let state = state.as_ref().unwrap();
                state.update.is_some() && state.job.is_none()
            });
            if can_install {
                start_update();
            } else {
                STATE.with(|state| state.borrow_mut().as_mut().unwrap().check_updates(true));
                crate::settings_window::refresh_if_open(flyout_settings_state());
            }
        }
        30 | 31 => {
            let Some(owner) = crate::settings_window::window().map(|window| window.0 as isize) else { return };
            // The dialog has a thread of its own, so the program goes on under it.
            STATE.with(|state| {
                state.borrow_mut().as_mut().unwrap().do_job(move || {
                    if code == 30 {
                        return Job::BackupPath(backup::ask_path(owner, Some(&backup::suggested_name())));
                    }
                    let chosen = backup::ask_path(owner, None);
                    Job::BackupRead(chosen.and_then(|path| path.map(|path| backup::read_file(&path).map(Box::new)).transpose()))
                });
            });
            crate::settings_window::refresh_if_open(flyout_settings_state());
        }
        32 => {
            if STATE.with(|state| state.borrow().as_ref().unwrap().demo) {
                return;
            }
            if let Err(problem) = backup::open_folder(crate::settings_window::window().unwrap_or(window)) {
                show_notice(window, Notice::warning(problem.text()), 8000);
            }
        }
        13 => unsafe {
            let _ = DestroyWindow(CONTROLLER.get());
        },
        _ => {}
    }
}

fn repaint_taskbars() {
    let readings = STATE.with(|state| state.borrow().as_ref().unwrap().visible());
    unsafe {
        sync_taskbars(&readings, true);
    }
}

fn tray_data(window: HWND) -> NOTIFYICONDATAW {
    let mut data = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: window,
        uID: TRAY_ICON_ID,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP,
        uCallbackMessage: WM_TRAYICON,
        ..Default::default()
    };
    let tip = wide("GearBar");
    let len = tip.len().saturating_sub(1).min(data.szTip.len() - 1);
    data.szTip[..len].copy_from_slice(&tip[..len]);
    data.szTip[len] = 0;
    data
}

unsafe fn load_app_icon() -> HICON {
    crate::app_icon::load()
}

/// Show a notification-area icon when the taskbar strip is off; remove it when the strip is on.
unsafe fn sync_tray_icon(window: HWND) {
    unsafe {
        let want = STATE.with(|state| !state.borrow().as_ref().unwrap().preferences.widget);
        let shown = TRAY_VISIBLE.get();
        if want == shown {
            return;
        }
        if want {
            let mut data = tray_data(window);
            data.hIcon = load_app_icon();
            if Shell_NotifyIconW(NIM_ADD, &data).as_bool() {
                TRAY_VISIBLE.set(true);
            }
        } else {
            let data = tray_data(window);
            let _ = Shell_NotifyIconW(NIM_DELETE, &data);
            TRAY_VISIBLE.set(false);
        }
    }
}

unsafe fn remove_tray_icon(window: HWND) {
    unsafe {
        if !TRAY_VISIBLE.get() {
            return;
        }
        let data = tray_data(window);
        let _ = Shell_NotifyIconW(NIM_DELETE, &data);
        TRAY_VISIBLE.set(false);
    }
}

fn monitor_name(window: HWND) -> Option<String> {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    let monitor = unsafe { MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST) };
    if !unsafe { GetMonitorInfoW(monitor, &mut info.monitorInfo) }.as_bool() {
        return None;
    }
    let name = gearbar::util::from_wide(&info.szDevice);
    (!name.is_empty()).then_some(name)
}

fn monitor_layout(name: &str) -> Option<(RECT, bool)> {
    struct Ctx<'a> {
        needle: &'a str,
        found: Option<(RECT, bool)>,
    }
    unsafe extern "system" fn each(monitor: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
        let ctx = unsafe { &mut *(data.0 as *mut Ctx<'_>) };
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if !unsafe { GetMonitorInfoW(monitor, &mut info.monitorInfo) }.as_bool() {
            return BOOL(1);
        }
        let device = gearbar::util::from_wide(&info.szDevice);
        if device.eq_ignore_ascii_case(ctx.needle) {
            let primary = info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0;
            ctx.found = Some((info.monitorInfo.rcMonitor, primary));
            return BOOL(0);
        }
        BOOL(1)
    }
    let mut ctx = Ctx { needle: name, found: None };
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(each), LPARAM(&mut ctx as *mut _ as isize));
    }
    ctx.found
}

/// Order like Windows Display Settings Identify: primary = Display 1, then left→right / top→bottom.
/// GDI names (`\\.\DISPLAY1`) often disagree with that numbering (e.g. primary can be DISPLAY2).
fn ordered_displays(names: impl IntoIterator<Item = String>) -> Vec<(String, String)> {
    let mut rows: Vec<(String, RECT, bool)> = names
        .into_iter()
        .map(|id| {
            let (rect, primary) = monitor_layout(&id).unwrap_or((RECT::default(), false));
            (id, rect, primary)
        })
        .collect();
    rows.sort_by(|a, b| match (a.2, b.2) {
        (true, false) => std::cmp::Ordering::Less,
        (false, true) => std::cmp::Ordering::Greater,
        _ => (a.1.left, a.1.top, &a.0).cmp(&(b.1.left, b.1.top, &b.0)),
    });
    rows.into_iter()
        .enumerate()
        .map(|(index, (id, _, _))| {
            let label = trf("Display {number}", &[("number", &(index + 1).to_string())]);
            (id, label)
        })
        .collect()
}

/// Whether `point` (client pixels) is on the toast's close glyph, with some room around it.
fn on_notice_close(window: HWND, point: POINT) -> bool {
    let s = |v: i32| strip::scaled(v, NOTICE_DPI.get());
    let mut client = RECT::default();
    unsafe {
        let _ = GetClientRect(window, &mut client);
    }
    let close_x = client.right - s(toast::PAD) - s(toast::CLOSE);
    point.x >= close_x - s(8) && point.y <= s(toast::HEADER_TOP + toast::HEADER) + s(8)
}

/// Shows an update's progress: the running toast takes the new content (no new fade-in), or a
/// toast comes up, unless the user closed this install's toast.
fn show_progress_notice(owner: HWND, content: Notice) {
    let showing = !NOTICE.get().is_invalid() && NOTICE_CONTENT.with(|c| c.borrow().as_ref().is_some_and(|n| n.progress.is_some()));
    if showing {
        NOTICE_CONTENT.with(|slot| *slot.borrow_mut() = Some(content));
        unsafe {
            let _ = InvalidateRect(Some(NOTICE.get()), None, false);
        }
    } else if !PROGRESS_HIDDEN.get() {
        show_notice(owner, content, 0);
    }
}

/// Dismiss the toast: it fades out drifting back towards its screen edge (see `anim`).
fn close_notice(owner: HWND) {
    unsafe {
        let _ = KillTimer(Some(owner), NOTICE_TIMER);
        let old = NOTICE.replace(HWND(std::ptr::null_mut()));
        if !old.is_invalid() {
            let shift = dpi::scaled(crate::anim::TOAST_SHIFT, NOTICE_DPI.get()) / 3;
            crate::anim::fade_out(old, if NOTICE_LEFT.get() { -shift } else { shift }, 0, move || {
                let _ = DestroyWindow(old);
            });
        }
        NOTICE_CONTENT.with(|content| content.borrow_mut().take());
    }
}

/// Remove the toast at once (a new one takes its place).
fn drop_notice(owner: HWND) {
    unsafe {
        let _ = KillTimer(Some(owner), NOTICE_TIMER);
        let old = NOTICE.replace(HWND(std::ptr::null_mut()));
        if !old.is_invalid() {
            crate::anim::cancel(old);
            let _ = DestroyWindow(old);
        }
        NOTICE_CONTENT.with(|content| content.borrow_mut().take());
    }
}

fn notice_colorref(rgb: [u8; 3]) -> COLORREF {
    COLORREF(u32::from(rgb[0]) | (u32::from(rgb[1]) << 8) | (u32::from(rgb[2]) << 16))
}

/// Toast on the left when the strip is left on that monitor; otherwise on the right.
fn notice_on_left(monitor: HMONITOR) -> bool {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    let name = if unsafe { GetMonitorInfoW(monitor, &mut info.monitorInfo) }.as_bool() {
        let device = gearbar::util::from_wide(&info.szDevice);
        (!device.is_empty()).then_some(device)
    } else {
        None
    };
    STATE.with(|state| {
        let state = state.borrow();
        let Some(state) = state.as_ref() else { return false };
        let current = current_displays();
        if let Some(name) = name.as_ref() {
            let placement = state.preferences.placement_among(name, &current);
            if placement.shows() {
                return placement.is_left();
            }
        }
        if let Some(id) = current.iter().find(|id| state.preferences.placement_among(id, &current).shows()) {
            return state.preferences.placement_among(id, &current).is_left();
        }
        state.preferences.default_placement.is_left()
    })
}

fn notice(owner: HWND, text: &str) {
    show_notice(owner, Notice::info(text.to_owned()), 6000);
}

/// Toast layout in 96-dpi pixels, after the Windows 11 notification: a header with the app icon,
/// name and close button, then the symbol, a semibold title and its detail lines.
mod toast {
    pub const WIDTH: i32 = 364;
    pub const PAD: i32 = 16;
    pub const HEADER_TOP: i32 = 14;
    pub const HEADER: i32 = 16;
    pub const BODY_TOP: i32 = HEADER_TOP + HEADER + 14;
    pub const SYMBOL: i32 = 32;
    /// From an icon to its text, in the header and the body: the app-wide 12 px.
    pub const GAP: i32 = 12;
    pub const LINE: i32 = 20;
    pub const CLOSE: i32 = 12;
    /// A progress bar under the text: its gap and thickness.
    pub const BAR_GAP: i32 = 12;
    pub const BAR: i32 = 4;
}

/// Paragraphs of a toast (title first) with their wrapped heights at `width` pixels, and the window
/// height they need. Used both to size the window and to paint it, so the two always agree.
fn notice_layout(hdc: HDC, content: &Notice, width: i32, dpi: i32) -> (Vec<(String, bool, i32)>, i32) {
    let s = |v: i32| strip::scaled(v, dpi);
    let text_w = (width - s(toast::PAD + toast::SYMBOL + toast::GAP + toast::PAD)).max(s(40));
    let title_font = ui_fonts::ui_semibold(-s(14));
    let body_font = ui_fonts::ui_regular(-s(14));
    let mut blocks = Vec::new();
    let paragraphs = std::iter::once((content.title.clone(), true))
        .chain(content.lines.iter().filter(|line| !line.is_empty()).take(6).map(|line| (line.clone(), false)));
    for (text, title) in paragraphs {
        unsafe {
            let _ = SelectObject(hdc, if title { title_font } else { body_font }.into());
            let mut buffer = wide(&text);
            let mut rc = RECT { left: 0, top: 0, right: text_w, bottom: 0 };
            let _ = DrawTextW(hdc, &mut buffer, &mut rc, DT_LEFT | DT_WORDBREAK | DT_NOPREFIX | DT_CALCRECT);
            // At most four wrapped lines per paragraph; the rest is cut with an ellipsis.
            blocks.push((text, title, rc.bottom.clamp(s(toast::LINE), s(toast::LINE * 4))));
        }
    }
    unsafe {
        let _ = DeleteObject(title_font.into());
        let _ = DeleteObject(body_font.into());
    }
    let text_h: i32 = blocks.iter().map(|block| block.2).sum();
    let bar = if content.progress.is_some() { s(toast::BAR_GAP + toast::BAR) } else { 0 };
    let height = s(toast::BODY_TOP) + text_h.max(s(toast::SYMBOL)) + bar + s(toast::PAD + 2);
    (blocks, height)
}

/// `timeout_ms == 0` keeps the toast until replaced or dismissed (used while a long job runs).
fn show_notice(owner: HWND, content: Notice, timeout_ms: u32) {
    drop_notice(owner);
    unsafe {
        // Bottom corner of the cursor monitor, same side as the taskbar strip on that display.
        let mut cursor = POINT::default();
        if GetCursorPos(&mut cursor).is_err() {
            cursor = POINT { x: 0, y: 0 };
        }
        let monitor = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let mut area = RECT::default();
        if GetMonitorInfoW(monitor, &mut info).as_bool() {
            area = info.rcWork;
        } else if SystemParametersInfoW(SPI_GETWORKAREA, 0, Some((&mut area as *mut RECT).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0))
            .is_err()
        {
            return;
        }
        let dpi = dpi::effective_at_point(cursor);
        let s = |v: i32| strip::scaled(v, dpi);
        // The width of a Windows toast; long texts wrap instead.
        let width = s(toast::WIDTH).min(area.right - area.left - 24);
        let height = {
            let hdc = GetDC(None);
            let (_, height) = notice_layout(hdc, &content, width, dpi);
            let _ = ReleaseDC(None, hdc);
            height
        };
        NOTICE_DPI.set(dpi);
        NOTICE_CONTENT.with(|slot| *slot.borrow_mut() = Some(content));
        let instance = GetModuleHandleW(None).ok();
        let brand = crate::app_icon::load();
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW | CS_DROPSHADOW,
            lpfnWndProc: Some(notice_proc),
            hInstance: instance.map(|h| h.into()).unwrap_or_default(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hIcon: brand,
            hIconSm: brand,
            lpszClassName: NOTICE_CLASS,
            ..Default::default()
        };
        let _ = RegisterClassExW(&class);
        let on_left = notice_on_left(monitor);
        let x = if on_left { area.left + 12 } else { area.right - width - 12 };
        let y = area.bottom - height - 12;
        let Ok(window) = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            NOTICE_CLASS,
            None,
            WS_POPUP,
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
        // Acrylic like the system toasts in the Windows 11 style (never takes focus).
        crate::fluent::prepare_popup(window);
        NOTICE.set(window);
        NOTICE_LEFT.set(on_left);
        // Fade in from the screen edge on the widget's side, like Windows' notifications.
        crate::anim::fade_in(window, if on_left { -s(crate::anim::TOAST_SHIFT) } else { s(crate::anim::TOAST_SHIFT) }, 0);
        let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
        let _ = InvalidateRect(Some(window), None, false);
        if timeout_ms > 0 {
            SetTimer(Some(owner), NOTICE_TIMER, timeout_ms, None);
        }
    }
}

unsafe extern "system" fn notice_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match message {
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let _ = BeginPaint(window, &mut ps);
                paint_notice(window);
                let _ = EndPaint(window, &ps);
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                let (action, progress) =
                    NOTICE_CONTENT.with(|c| c.borrow().as_ref().map(|n| (n.action, n.progress.is_some()))).unwrap_or((None, false));
                let point = POINT { x: (lparam.0 & 0xFFFF) as i16 as i32, y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32 };
                let on_close = on_notice_close(window, point);
                let controller = CONTROLLER.get();
                close_notice(controller);
                if progress {
                    PROGRESS_HIDDEN.set(true);
                }
                if let Some(action) = action.filter(|_| !on_close) {
                    let _ = PostMessageW(Some(controller), WM_NOTICE_ACTION, WPARAM(action as usize), LPARAM(0));
                }
                LRESULT(0)
            }
            WM_SETCURSOR if NOTICE_CONTENT.with(|c| c.borrow().as_ref().is_some_and(|n| n.action.is_some())) => {
                let mut point = POINT::default();
                let _ = GetCursorPos(&mut point);
                let _ = ScreenToClient(window, &mut point);
                let _ = SetCursor(LoadCursorW(None, if on_notice_close(window, point) { IDC_ARROW } else { IDC_HAND }).ok());
                LRESULT(1)
            }
            WM_NCACTIVATE => crate::fluent::nc_activate(window, wparam, lparam),
            WM_ERASEBKGND => LRESULT(1),
            _ => DefWindowProcW(window, message, wparam, lparam),
        }
    }
}

fn paint_notice(window: HWND) {
    let Some(content) = NOTICE_CONTENT.with(|slot| slot.borrow().clone()) else { return };
    let dpi = NOTICE_DPI.get();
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
        render_notice(memory, client, &content, dpi);
        crate::fluent::present(window, hdc, memory, bits, client.right, client.bottom);
        let _ = SelectObject(memory, previous);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(memory);
        let _ = ReleaseDC(Some(window), hdc);
    }
}

fn render_notice(memory: HDC, client: RECT, content: &Notice, dpi: i32) {
    let s = |v: i32| strip::scaled(v, dpi);
    unsafe {
        let palette = crate::theme::get();
        let bg = CreateSolidBrush(COLORREF(palette.bg));
        let _ = FillRect(memory, &client, bg);
        let _ = DeleteObject(bg.into());
        SetBkMode(memory, TRANSPARENT);
        let pad = s(toast::PAD);

        // Header: app icon, app name (caption), close glyph.
        let header_top = s(toast::HEADER_TOP);
        let header = s(toast::HEADER);
        let icon = crate::app_icon::load_sized(header);
        if !icon.is_invalid() {
            let _ = DrawIconEx(memory, pad, header_top, icon, header, header, 0, None, DI_NORMAL);
            let _ = DestroyIcon(icon);
        }
        let caption = ui_fonts::ui_regular(-s(12));
        let _ = SelectObject(memory, caption.into());
        SetTextColor(memory, COLORREF(palette.text_secondary));
        let close = s(toast::CLOSE);
        let close_x = client.right - pad - close;
        let mut name = wide("GearBar");
        // Capitals centred on the header icon (DT_VCENTER centres the line box, which sits high).
        let name_top = ui_fonts::cap_centered_y(memory, header_top + header / 2);
        let mut name_rc =
            RECT { left: pad + header + s(toast::GAP), top: name_top, right: close_x - s(toast::GAP), bottom: header_top + header + s(8) };
        let _ = DrawTextW(memory, &mut name, &mut name_rc, DT_LEFT | DT_TOP | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX);
        gearbar::icons::draw_glyph(
            memory,
            gearbar::icons::Icon::Close.glyph(),
            close_x,
            header_top + (header - close) / 2,
            close,
            COLORREF(palette.icon_muted),
        );

        // Body: symbol centred on the text block, then the title and its details, wrapped.
        let (blocks, _) = notice_layout(memory, content, client.right, dpi);
        let text_h: i32 = blocks.iter().map(|block| block.2).sum();
        let body_top = s(toast::BODY_TOP);
        let symbol = s(toast::SYMBOL);
        gearbar::icons::draw_glyph(
            memory,
            content.glyph,
            pad,
            body_top + (text_h - symbol).max(0) / 2,
            symbol,
            notice_colorref(content.color),
        );
        let text_left = pad + symbol + s(toast::GAP);
        let text_right = client.right - pad;
        let mut y = body_top + (symbol - text_h).max(0) / 2;
        let title_font = ui_fonts::ui_semibold(-s(14));
        let body_font = ui_fonts::ui_regular(-s(14));
        for (text, title, height) in blocks {
            let (font, color) = if title { (title_font, palette.text) } else { (body_font, palette.text_secondary) };
            let _ = SelectObject(memory, font.into());
            SetTextColor(memory, COLORREF(color));
            let mut text = wide(&text);
            let mut rc = RECT { left: text_left, top: y, right: text_right, bottom: y + height };
            let _ = DrawTextW(memory, &mut text, &mut rc, DT_LEFT | DT_WORDBREAK | DT_END_ELLIPSIS | DT_NOPREFIX | DT_EDITCONTROL);
            y += height;
        }
        if let Some(done) = content.progress {
            // The track in the divider colour, the part done in the accent, like Windows' own bars.
            let top = y.max(body_top + symbol) + s(toast::BAR_GAP);
            let bar = s(toast::BAR);
            let track = RECT { left: text_left, top, right: text_right, bottom: top + bar };
            crate::fluent::fill_round(memory, track, bar, palette.divider);
            let filled = ((text_right - text_left) as f32 * done.clamp(0.0, 1.0)).round() as i32;
            if filled > 0 {
                crate::fluent::fill_round(
                    memory,
                    RECT { right: text_left + filled.max(bar), ..track },
                    bar,
                    crate::theme::chrome_accent().0,
                );
            }
        }

        let _ = DeleteObject(caption.into());
        let _ = DeleteObject(title_font.into());
        let _ = DeleteObject(body_font.into());
    }
}

fn complete_job(window: HWND, job: Job) {
    match job {
        Job::Report(text) => {
            if support::copy_to_clipboard(window, &text) {
                show_notice(
                    window,
                    Notice::with(gearbar::icons::Icon::Check, tr("Device report copied to clipboard."), String::new()),
                    6000,
                );
            } else {
                show_notice(window, Notice::warning(tr("Could not copy the device report.")), 6000);
            }
        }
        Job::Update(Ok(update), manual) => {
            // Each version is announced once a run; the settings offer it the whole time.
            let new_number = STATE.with(|state| {
                let mut state = state.borrow_mut();
                let state = state.as_mut().unwrap();
                let version = update.as_ref().map(|release| release.version.clone());
                let announce = version.is_some() && version != state.notified_update;
                if announce {
                    state.notified_update = version;
                }
                let number = update.as_ref().filter(|_| announce).map(|release| release.number().to_owned());
                state.update = update;
                number
            });
            crate::settings_window::refresh_if_open(flyout_settings_state());
            let found = STATE.with(|state| state.borrow().as_ref().unwrap().update.is_some());
            if manual {
                if found {
                    confirm_update();
                } else {
                    notice(window, &tr("No newer release is available."));
                }
            } else if let Some(number) = new_number {
                let line = trf("GearBar {version} is ready. Click to install it.", &[("version", &number)]);
                let notice = Notice::with(gearbar::icons::Icon::Download, tr("Update available"), line);
                show_notice(window, Notice { action: Some(NoticeAction::InstallUpdate), ..notice }, 30_000);
            }
        }
        Job::Update(Err(error), manual) => {
            if manual {
                let text = trf(
                    "Could not check for updates:\n{error}\n\nNew versions are also on GitHub:\n{url}",
                    &[("error", &error), ("url", updater::PAGE)],
                );
                show_notice(window, Notice::warning(text), 8000);
            } else {
                // No connection or no answer: look again soon, not in hours.
                STATE.with(|state| state.borrow_mut().as_mut().unwrap().next_update = Instant::now() + UPDATE_RETRY);
            }
        }
        // The successor of a program without an installer waits for this one to end.
        Job::Install(Ok(true)) => unsafe {
            let _ = DestroyWindow(window);
        },
        Job::BackupPath(Ok(Some(path))) => STATE.with(|state| {
            let mut state = state.borrow_mut();
            let state = state.as_mut().unwrap();
            let preferences = state.preferences.to_json();
            state.do_job(move || Job::BackupSaved(backup::save(&path, &backup::Settings::now(preferences)).map(|()| path)));
        }),
        Job::BackupSaved(Ok(path)) => {
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            show_notice(window, Notice::with(gearbar::icons::Icon::Check, tr("Copy saved"), name), 6000);
        }
        Job::BackupPath(Err(problem)) | Job::BackupSaved(Err(problem)) => {
            show_notice(window, Notice::warning(trf("Could not save the copy:\n{error}", &[("error", &problem.text())])), 8000);
        }
        Job::BackupRead(Ok(Some(backup))) => restore_backup(window, &backup),
        Job::BackupRead(Err(problem)) => restore_failed(window, &problem.text()),
        Job::Install(Err(error)) => {
            // Nothing was installed: the next check offers it again.
            UPDATE_STEP.lock().unwrap_or_else(|e| e.into_inner()).take();
            STATE.with(|state| {
                let mut state = state.borrow_mut();
                let state = state.as_mut().unwrap();
                state.notified_update = None;
                state.next_update = Instant::now() + UPDATE_RETRY;
            });
            crate::settings_window::refresh_if_open(flyout_settings_state());
            show_notice(window, Notice::warning(trf("Could not install the update:\n{error}", &[("error", &error)])), 10_000);
        }
        _ => {}
    }
}

/// Not while STATE is borrowed: Windows tells every window about the change at once, this program's
/// too (WM_SETTINGCHANGE).
fn restore_pointer(wanted: gearbar::pointer::PointerState) {
    let now = gearbar::pointer::read();
    if wanted.speed != now.speed {
        gearbar::pointer::set_speed(wanted.speed, true);
    }
    if wanted.precision != now.precision {
        gearbar::pointer::set_precision(wanted.precision);
    }
}

fn restore_failed(window: HWND, error: &str) {
    show_notice(window, Notice::warning(trf("Could not restore the copy:\n{error}", &[("error", error)])), 8000);
}

/// Asks, then restores a backup; the running program takes everything over.
fn restore_backup(window: HWND, backup: &Backup) {
    let question = trf(
        "Restore the copy from {date}?\n\nDevices in it: {count}. It replaces your current settings; a copy of them is saved first.",
        &[("date", &backup.date()), ("count", &backup.device_count().to_string())],
    );
    // STATE is free while the dialog runs its own message loop.
    if !crate::settings_window::under_dialog(|| flyout::show_confirm_dialog(&question)) {
        return;
    }
    if let Err(error) = STATE.with(|state| state.borrow_mut().as_mut().unwrap().restore(backup)) {
        restore_failed(window, &error);
        return;
    }
    let (strip, all, startup) = STATE.with(|state| {
        let state = state.borrow();
        let state = state.as_ref().unwrap();
        let preferences = &state.preferences;
        crate::theme::set_light(preferences.light);
        crate::theme::set_low_battery(preferences.low_battery);
        strip::set_style(preferences.strip_style);
        crate::i18n::set_language(&preferences.language);
        (state.visible(), state.flyout_devices(), preferences.apply_startup())
    });
    unsafe {
        sync_taskbars(&strip, true);
        sync_tray_icon(window);
    }
    if let Some(pointer) = backup.pointer {
        restore_pointer(pointer);
    }
    flyout::on_theme_changed();
    show_lighting_switched();
    refresh_flyout();
    // Its history is read when it paints.
    chart::refresh_names(&all);
    chart::repaint_if_open();
    if startup {
        show_notice(window, Notice::with(gearbar::icons::Icon::Check, tr("Copy restored"), backup.date()), 6000);
    } else {
        show_notice(window, Notice::warning(tr("Could not change Windows startup.")), 6000);
    }
}

fn start_update() {
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        let state = state.as_mut().unwrap();
        if state.job.is_none() && state.update.is_some() {
            state.install_update();
        }
    });
    crate::settings_window::refresh_if_open(flyout_settings_state());
}

fn current_displays() -> BTreeSet<String> {
    let mut current = BTreeSet::new();
    unsafe {
        if let Ok(primary) = FindWindowW(w!("Shell_TrayWnd"), None)
            && let Some(display) = monitor_name(primary)
        {
            current.insert(display);
        }
        let mut after = None;
        while let Ok(bar) = FindWindowExW(None, after, w!("Shell_SecondaryTrayWnd"), None) {
            if let Some(display) = monitor_name(bar) {
                current.insert(display);
            }
            after = Some(bar);
        }
    }
    current
}

#[cfg(test)]
mod hold_tests {
    use super::*;

    #[test]
    fn charging_without_a_level_is_shown_as_charging() {
        let headset = DeviceStatus { key: "razer:nari".into(), percent: -1, charging: true, ..Default::default() };
        let shown = level_or_charging(headset.clone()).unwrap();
        assert_eq!((shown.percent, shown.level_text.as_str(), shown.charging), (-1, "?", true));
        assert_eq!(level_or_charging(DeviceStatus { charging: false, full: true, ..headset.clone() }).map(|r| r.percent), Some(100));
        // No level and not on power, or off: dropped (the last reading stays).
        assert!(level_or_charging(DeviceStatus { charging: false, ..headset.clone() }).is_none());
        assert!(level_or_charging(DeviceStatus { connected: false, ..headset.clone() }).is_none());
        // A level, or a coarse one, passes as it is.
        assert_eq!(level_or_charging(DeviceStatus { percent: 40, ..headset.clone() }).map(|r| r.level_text), Some(String::new()));
        assert_eq!(
            level_or_charging(DeviceStatus { level_text: "Low".into(), charging: false, ..headset }).map(|r| r.level_text),
            Some("Low".into())
        );
    }

    fn mouse(connected: bool, charging: bool) -> DeviceStatus {
        DeviceStatus {
            key: "razer:mouse".into(),
            name: "Razer Basilisk V3 Pro".into(),
            kind: DeviceKind::Mouse,
            percent: 70,
            connected,
            charging,
            hw: Some((0x1532, 0x00AB)),
            ..Default::default()
        }
    }

    /// Mouse put on its cable: the receiver says "off" before the cable path answers.
    #[test]
    fn online_device_is_held_while_its_receiver_reads_it_off() {
        let mut observed = vec![mouse(false, false)];
        hold_online(&mut observed, &[mouse(true, false)], |_| true);
        assert!(observed.len() == 1 && observed[0].connected);
    }

    /// Once the cable path answers, its reading (charging) wins.
    #[test]
    fn a_live_reading_is_never_replaced() {
        let mut observed = vec![mouse(true, true)];
        hold_online(&mut observed, &[mouse(true, false)], |_| true);
        assert!(observed[0].charging);
    }

    /// The sound fix turns off only the microphone of a device that also plays sound.
    #[test]
    fn sound_fix_needs_headphones_and_a_live_microphone() {
        use gearbar::audio_endpoints::{DeviceAudio, FlowState};
        let flow = |disallowed| Some(FlowState { disallowed, live: !disallowed, muted: Some(false) });
        assert_eq!(mic_fix_for(Some(&DeviceAudio { output: flow(false), input: flow(false) })), Some(true));
        assert_eq!(mic_fix_for(Some(&DeviceAudio { output: flow(false), input: flow(true) })), Some(false));
        assert_eq!(mic_fix_for(Some(&DeviceAudio { output: None, input: flow(false) })), Some(false));
        assert_eq!(mic_fix_for(Some(&DeviceAudio { output: flow(false), input: None })), None);
        assert_eq!(mic_fix_for(None), None);
    }

    /// Receiver pulled out: shown as off at once.
    #[test]
    fn unplugged_hardware_is_not_held() {
        let mut observed = vec![mouse(false, false)];
        hold_online(&mut observed, &[mouse(true, false)], |_| false);
        assert!(!observed[0].connected);
    }
}

#[cfg(test)]
mod render_tests {
    use super::*;
    use crate::render_test::render_to;

    /// Renders toasts (dark and light, 150 %): a two-line one, an update's download with its bar
    /// and the update's announcement; see `render_test` to look at them.
    #[test]
    fn notice_renders() {
        let dpi = 144;
        let announced = Notice {
            action: Some(NoticeAction::InstallUpdate),
            ..Notice::with(gearbar::icons::Icon::Download, tr("Update available"), "GearBar 1.7.6 is ready. Click to install it.".into())
        };
        let notices = [
            (
                "toast",
                Notice::with(
                    gearbar::icons::Icon::Check,
                    "Device report copied to clipboard.".into(),
                    "Paste it into an issue to help add your device.".into(),
                ),
            ),
            ("toast-download", update_notice("1.7.6", updater::Step::Download(2_200_000, Some(5_280_021)))),
            ("toast-update", announced),
        ];
        let width = strip::scaled(toast::WIDTH, dpi);
        for (name, notice) in &notices {
            let height = unsafe {
                let memory = CreateCompatibleDC(None);
                let (_, height) = notice_layout(memory, notice, width, dpi);
                let _ = DeleteDC(memory);
                height
            };
            for light in [false, true] {
                crate::theme::set_light(light);
                render_to(&format!("{name}-{}", if light { "light" } else { "dark" }), width, height, |memory, client| {
                    render_notice(memory, client, notice, dpi);
                });
            }
        }
        crate::theme::set_light(false);
    }

    #[test]
    fn an_update_shows_each_step_once() {
        let mb = 1024 * 1024;
        assert_eq!(step_shown(updater::Step::Download(mb, Some(4 * mb))), (0, 25));
        assert_eq!(step_shown(updater::Step::Download(mb + 1, Some(4 * mb))), (0, 25));
        assert_ne!(step_shown(updater::Step::Download(4 * mb, Some(4 * mb))), step_shown(updater::Step::Verify));
        let notice = update_notice("1.7.6", updater::Step::Download(mb, Some(4 * mb)));
        assert_eq!(notice.progress, Some(0.25));
        assert!(update_notice("1.7.6", updater::Step::Install).progress.is_some());
        assert!(notice.action.is_none());
    }
}
