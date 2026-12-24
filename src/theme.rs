//! Shared light / dark palette for flyout, chart, toasts, and themed dialogs.
//! The optional Windows 11 style swaps in the WinUI 3 colour tokens and the system accent colour.
use std::cell::Cell;

use windows::Win32::Foundation::COLORREF;

thread_local! {
    static LIGHT: Cell<bool> = const { Cell::new(false) };
}

#[derive(Clone, Copy)]
pub struct Palette {
    pub light: bool,
    /// What the material behind the windows usually looks like, or the solid colour in its place.
    pub base: u32,
    pub bg: u32,
    pub cascade_bg: u32,
    pub hover: u32,
    pub selected: u32,
    pub border: u32,
    pub divider: u32,
    pub edit_bg: u32,
    pub drag_hole: u32,
    pub drag_float: u32,
    pub button: u32,
    pub text: u32,
    pub text_secondary: u32,
    pub text_muted: u32,
    pub icon: u32,
    pub icon_muted: u32,
    pub plot_bg: u32,
    /// Footer command bar (darker layer in the Windows 11 style; same as `bg` otherwise).
    pub layer: u32,
    /// Settings window cards and their hover fill.
    pub card: u32,
    pub card_hover: u32,
}

pub fn set_light(light: bool) {
    LIGHT.with(|c| c.set(light));
}

pub fn is_light() -> bool {
    LIGHT.with(|c| c.get())
}

pub fn get() -> Palette {
    let base = match (is_light(), crate::acrylic::wanted()) {
        (false, true) => 0x21,
        (false, false) => 0x1C,
        (true, true) => 0xE5,
        (true, false) => 0xEE,
    };
    if is_light() { fluent_light(base) } else { fluent_dark(base) }
}

/// UI chrome accent (footer actions, settings values, selection): the Windows accent.
pub fn chrome_accent_rgb() -> [u8; 3] {
    system_accent_rgb()
}

pub fn chrome_accent() -> COLORREF {
    let [r, g, b] = chrome_accent_rgb();
    COLORREF(u32::from(r) | (u32::from(g) << 8) | (u32::from(b) << 16))
}

/// Windows accent colour as WinUI uses it for text and fills: AccentLight2 on dark surfaces,
/// AccentDark1 on light ones. `AccentPalette` holds eight RGBA entries, Light3 first.
pub fn system_accent_rgb() -> [u8; 3] {
    accent_rgb_on(is_light())
}

/// The Windows accent shade that reads on a light (`on_light`) or dark surface, as Windows picks
/// it: AccentPalette Dark1 on light surfaces, Light2 on dark ones.
pub fn accent_rgb_on(on_light: bool) -> [u8; 3] {
    let index = if on_light { 4 } else { 1 };
    gearbar::util::reg_get_binary(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Accent", "AccentPalette")
        .filter(|palette| palette.len() >= 32)
        .map(|palette| [palette[index * 4], palette[index * 4 + 1], palette[index * 4 + 2]])
        .unwrap_or(if on_light { [0x00, 0x5F, 0xB8] } else { [0x60, 0xCD, 0xFF] })
}

/// Text drawn on an accent fill (WinUI TextOnAccentFillColorPrimary).
pub fn on_accent_rgb() -> [u8; 3] {
    if is_light() { [0xFF, 0xFF, 0xFF] } else { [0x00, 0x00, 0x00] }
}

/// Low-battery red (WinUI SystemFillColorCritical on light; a clearer red than its pink on dark).
pub fn critical_rgb() -> [u8; 3] {
    level_red(is_light())
}

/// The low-battery warning level the user picked (Settings), which is where a level turns red.
static LOW_BATTERY: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(15);

pub fn set_low_battery(percent: i32) {
    LOW_BATTERY.store(percent, std::sync::atomic::Ordering::Relaxed);
}

/// Level colours: red at the low-battery warning level or less (15 % by default), yellow up to
/// twice that (30 %), otherwise none (the normal text colour). Not while charging. `on_light`
/// picks the shades for light surfaces.
pub fn level_rgb(percent: i32, charging: bool, on_light: bool) -> Option<[u8; 3]> {
    let low = LOW_BATTERY.load(std::sync::atomic::Ordering::Relaxed);
    if charging || percent < 0 {
        None
    } else if percent <= low {
        Some(level_red(on_light))
    } else if percent <= low * 2 {
        Some(level_yellow(on_light))
    } else {
        None
    }
}

/// Colour of the bolt of a charging battery: the Windows accent. The battery itself keeps its
/// usual colour (`level_rgb`, or the plain ink), like the Windows battery flyout.
pub fn bolt_rgb(on_light: bool) -> [u8; 3] {
    accent_rgb_on(on_light)
}

fn level_red(on_light: bool) -> [u8; 3] {
    if on_light { [0xC4, 0x2B, 0x1C] } else { [0xFF, 0x63, 0x63] }
}

fn level_yellow(on_light: bool) -> [u8; 3] {
    if on_light { [0x9D, 0x5D, 0x00] } else { [0xFC, 0xD1, 0x00] }
}

/// WinUI SystemFillColorCaution.
pub fn caution_rgb() -> [u8; 3] {
    if is_light() { [0x9D, 0x5D, 0x00] } else { [0xFC, 0xE1, 0x00] }
}

/// `level` under a layer of white (`top` 255) or black (0) at `alpha`.
const fn layer(level: u32, top: u32, alpha: u32) -> u32 {
    (top * alpha + level * (255 - alpha) + 127) / 255
}

const fn grey(level: u32) -> u32 {
    level * 0x01_0101
}

/// Windows 11 dark: the layers WinUI and the quick settings put on the material (white at the
/// alphas of LayerOnAcrylicFillColorDefault, SubtleFillColor*, ControlFillColor*), as they look on
/// a material of brightness `base`.
fn fluent_dark(base: u32) -> Palette {
    let panel = layer(base, 255, 0x09);
    let on_panel = |alpha: u32| grey(layer(panel, 255, alpha));
    Palette {
        light: false,
        base: grey(base),
        bg: grey(panel),
        cascade_bg: grey(panel),
        hover: on_panel(0x0F),
        selected: on_panel(0x0A),
        border: on_panel(0x1E),
        divider: on_panel(0x12),
        edit_bg: grey(layer(panel, 0, 0x30)),
        drag_hole: grey(layer(panel, 0, 0x30)),
        drag_float: on_panel(0x0F),
        button: on_panel(0x0F),
        text: 0x00_ff_ff_ff,
        text_secondary: 0x00_cc_cc_cc,
        text_muted: 0x00_9e_9e_9e,
        icon: 0x00_ff_ff_ff,
        icon_muted: 0x00_9e_9e_9e,
        plot_bg: grey(layer(panel, 0, 0x20)),
        layer: grey(base),
        card: on_panel(0x0D),
        card_hover: on_panel(0x15),
    }
}

/// Windows 11 light, made the same way.
fn fluent_light(base: u32) -> Palette {
    let panel = layer(base, 255, 0x40);
    let white = |alpha: u32| grey(layer(panel, 255, alpha));
    let black = |alpha: u32| grey(layer(panel, 0, alpha));
    Palette {
        light: true,
        base: grey(base),
        bg: grey(panel),
        cascade_bg: grey(panel),
        hover: black(0x09),
        selected: black(0x06),
        border: black(0x1A),
        divider: black(0x0F),
        edit_bg: white(0xB3),
        drag_hole: black(0x0F),
        drag_float: white(0xB3),
        button: white(0xB3),
        text: 0x00_1a_1a_1a,
        text_secondary: 0x00_5a_5a_5a,
        text_muted: 0x00_80_80_80,
        icon: 0x00_1a_1a_1a,
        icon_muted: 0x00_80_80_80,
        plot_bg: white(0x60),
        layer: grey(base),
        card: white(0xB3),
        card_hover: white(0x80),
    }
}
