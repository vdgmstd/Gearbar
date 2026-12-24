//! The card that appears while the pointer rests on the taskbar widget: every device of the widget
//! with its name, state and battery level in percent, in the manner of a Windows 11 tooltip
//! (rounded, bordered, soft shadow; fades and rises in, fades out). A per-pixel-alpha layered
//! window: it never takes focus and lets clicks through.
use std::cell::RefCell;

use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

use gearbar::audio_endpoints as audio;
use gearbar::device::DeviceStatus;
use gearbar::i18n::tr;
use gearbar::icons::{self, Icon};
use gearbar::{ui_fonts, util::wide};

use crate::{anim, dpi, theme};

const CLASS: windows::core::PCWSTR = w!("GearBarHoverCard");
/// Room around the card for its shadow (96-dpi pixels).
const SHADOW: i32 = 12;
const RADIUS: i32 = 8;
/// A device row exactly as in the flyout: 12 px margins, 62 px rows, 24 px device icons, 12 px
/// from an icon to its text, two lines of text with baselines 20 px apart, the taskbar's battery.
const PAD_X: i32 = 12;
const PAD_Y: i32 = 0;
const ROW: i32 = 62;
const ICON: i32 = 24;
const GAP: i32 = 12;
const PITCH: i32 = 20;
/// Between the battery glyph and its percentage, and between the text and that cluster.
const LEVEL_GAP: i32 = 6;
const CLUSTER_GAP: i32 = 24;
/// Struck headphones / microphone before the battery: size and the space after each.
const BADGE: i32 = 16;
/// Distance between the card and the taskbar.
const OFFSET: i32 = 8;
/// How far the card rises while it fades in.
const RISE: i32 = 10;
/// The common timing (see `anim`): a soft entrance, a quicker exit; the glide between devices
/// takes as long as an entrance.
const SHOW_MS: u64 = anim::OPEN_MS;
const HIDE_MS: u64 = anim::CLOSE_MS;
const SWITCH_MS: u64 = anim::OPEN_MS;

struct Card {
    window: HWND,
    /// The strip window the card belongs to.
    owner: HWND,
    memory: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    size: SIZE,
    /// Final top-left corner and the direction it rises from (towards the taskbar).
    at: POINT,
    from: POINT,
    shown: bool,
    /// The device the card is for (None: every device, used on vertical taskbars).
    key: Option<String>,
}

thread_local! {
    /// Where the card was last drawn (mid-animation too): a glide to another device starts there.
    static LAST_AT: std::cell::Cell<POINT> = const { std::cell::Cell::new(POINT { x: 0, y: 0 }) };
    static CARD: RefCell<Option<Card>> = const { RefCell::new(None) };
}

unsafe extern "system" fn card_proc(
    window: HWND,
    message: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    unsafe {
        match message {
            // Never in the way of the pointer or the keyboard.
            WM_NCHITTEST => windows::Win32::Foundation::LRESULT(HTTRANSPARENT as isize),
            WM_MOUSEACTIVATE => windows::Win32::Foundation::LRESULT(MA_NOACTIVATE as isize),
            _ => DefWindowProcW(window, message, wparam, lparam),
        }
    }
}

fn window() -> Option<HWND> {
    unsafe {
        let instance = GetModuleHandleW(None).ok()?;
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(card_proc),
            hInstance: instance.into(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        let _ = RegisterClassExW(&class);
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            CLASS,
            None,
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance.into()),
            None,
        )
        .ok()
    }
}

fn state_text(reading: &DeviceStatus) -> String {
    if reading.charging && (reading.connected || reading.asleep) {
        tr("Charging")
    } else if reading.asleep {
        tr("asleep")
    } else if !reading.connected {
        tr("disconnected")
    } else if let Some(why) = reading.no_level.filter(|_| reading.percent < 0) {
        crate::flyout::no_level_text(why)
    } else if reading.full {
        tr("Fully charged")
    } else if !reading.via.is_empty() {
        tr(&reading.via)
    } else {
        String::new()
    }
}

fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map(|first| first.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

fn level_text(reading: &DeviceStatus) -> String {
    if reading.percent >= 0 {
        format!("{}%", reading.percent)
    } else if !reading.level_text.is_empty() {
        reading.level_text.clone()
    } else {
        "—".into()
    }
}

fn text_width(hdc: HDC, font: HFONT, text: &str) -> i32 {
    unsafe {
        let _ = SelectObject(hdc, font.into());
        let mut size = SIZE::default();
        let _ = GetTextExtentPoint32W(hdc, &wide(text), &mut size);
        size.cx
    }
}

/// One line of text whose TextOut top is `top`, clipped with an ellipsis to `left..right`.
fn draw_line(hdc: HDC, font: HFONT, color: u32, text: &str, left: i32, top: i32, right: i32, flags: DRAW_TEXT_FORMAT) {
    unsafe {
        let _ = SelectObject(hdc, font.into());
        SetTextColor(hdc, COLORREF(color));
        let mut rect = RECT { left, top, right, bottom: top + 4096 };
        let _ = DrawTextW(hdc, &mut wide(text), &mut rect, flags | DT_SINGLELINE | DT_TOP | DT_NOPREFIX | DT_END_ELLIPSIS);
    }
}

fn bgr(rgb: [u8; 3]) -> u32 {
    u32::from(rgb[0]) | (u32::from(rgb[1]) << 8) | (u32::from(rgb[2]) << 16)
}

/// Signed distance from `(x, y)` to a rounded rectangle (negative inside).
fn rounded_distance(x: f32, y: f32, rect: (f32, f32, f32, f32), radius: f32) -> f32 {
    let (left, top, right, bottom) = rect;
    let (cx, cy) = ((left + right) / 2.0, (top + bottom) / 2.0);
    let (bx, by) = ((right - left) / 2.0 - radius, (bottom - top) / 2.0 - radius);
    let (qx, qy) = ((x - cx).abs() - bx, (y - cy).abs() - by);
    let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    outside + qx.max(qy).min(0.0) - radius
}

/// Turn the painted card (opaque RGB, alpha unset) into premultiplied BGRA with rounded corners,
/// a 1 px border and a soft drop shadow in the margin.
pub(crate) fn finish_pixels(pixels: &mut [u32], width: i32, height: i32, margin: f32, radius: f32, border: u32, shadow: f32) {
    let rect = (margin, margin, width as f32 - margin, height as f32 - margin);
    let lift = margin / 6.0;
    let border = (((border & 0xff) << 16) | (border & 0xff00) | ((border >> 16) & 0xff)) & 0x00ff_ffff;
    for y in 0..height {
        for x in 0..width {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let d = rounded_distance(px, py, rect, radius);
            let coverage = (0.5 - d).clamp(0.0, 1.0);
            let index = (y * width + x) as usize;
            let mut color = pixels[index] & 0x00ff_ffff;
            // The border: the outermost pixel of the card.
            let edge = (1.5 + d).clamp(0.0, 1.0);
            if edge > 0.0 {
                color = mix(color, border, edge);
            }
            // Shadow: softly fading below and around, a little lower than the card.
            let sd = rounded_distance(px, py - lift, rect, radius);
            let falloff = (1.0 - (sd.max(0.0) / (margin - lift)).min(1.0)).powi(2);
            let shade = shadow * falloff;
            let alpha = coverage + shade * (1.0 - coverage);
            let channel = |shift: u32| -> u32 { ((((color >> shift) & 0xff) as f32) * coverage).round() as u32 };
            pixels[index] = ((alpha * 255.0).round() as u32) << 24 | channel(16) << 16 | channel(8) << 8 | channel(0);
        }
    }
}

fn mix(a: u32, b: u32, t: f32) -> u32 {
    let lerp = |shift: u32| -> u32 {
        let (x, y) = (((a >> shift) & 0xff) as f32, ((b >> shift) & 0xff) as f32);
        (x + (y - x) * t).round() as u32
    };
    lerp(16) << 16 | lerp(8) << 8 | lerp(0)
}

/// Paint the card for `readings` into a new top-down DIB selected into `memory`.
fn paint(memory: HDC, readings: &[DeviceStatus], dpi: i32) -> Option<(HBITMAP, HGDIOBJ, SIZE)> {
    let s = |v: i32| dpi::scaled(v, dpi);
    let palette = theme::get();
    let light = theme::is_light();
    // The flyout's fonts: semibold names, regular state lines.
    let name_font = ui_fonts::ui_semibold(-s(15));
    let state_font = ui_fonts::ui_regular(-s(13));
    let level_font = ui_fonts::ui_semibold(-s(15));
    let rows: Vec<(&DeviceStatus, String, String)> =
        readings.iter().map(|reading| (reading, capitalized(&state_text(reading)), level_text(reading))).collect();
    let owners: Vec<audio::Owner> = readings.iter().map(|r| audio::Owner { key: r.key.clone(), hw: r.hw }).collect();
    let sound = audio::snapshot(&owners);
    let badges: Vec<Vec<(Icon, bool)>> = readings.iter().map(|r| off_badges(sound.get(&r.key), r.icon())).collect();
    let badges_w = badges.iter().map(|b| b.len() as i32 * (s(BADGE) + s(LEVEL_GAP))).max().unwrap_or(0);
    let text_w = rows
        .iter()
        .map(|(reading, state, _)| text_width(memory, name_font, &reading.name).max(text_width(memory, state_font, state)))
        .max()
        .unwrap_or(0);
    // The taskbar's battery; with the level inside it the number is not repeated beside it.
    let level_inside = crate::strip::battery_shows_level();
    let rows: Vec<(&DeviceStatus, String, String)> = rows
        .into_iter()
        .map(|(reading, state, level)| {
            let level = if level_inside && reading.percent >= 0 { String::new() } else { level };
            (reading, state, level)
        })
        .collect();
    let battery_w = gearbar::battery::size(dpi).0;
    let level_w = rows.iter().map(|(_, _, level)| text_width(memory, level_font, level)).max().unwrap_or(0);
    let level_w = if level_w > 0 { level_w.max(text_width(memory, level_font, "100%")) + s(LEVEL_GAP) } else { 0 };
    let right_w = badges_w + battery_w + level_w;
    let card_w = (s(PAD_X) + s(ICON) + s(GAP) + text_w.min(s(260)) + s(CLUSTER_GAP) + right_w + s(PAD_X)).max(s(220));
    let card_h = s(PAD_Y) * 2 + s(ROW) * rows.len().max(1) as i32;
    let margin = s(SHADOW);
    let size = SIZE { cx: card_w + margin * 2, cy: card_h + margin * 2 };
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
    unsafe {
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let bitmap = CreateDIBSection(Some(memory), &info, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
        let previous = SelectObject(memory, bitmap.into());
        // The flyout's surface and border, so the card reads as one of our windows.
        let card_bg = palette.bg;
        let brush = CreateSolidBrush(COLORREF(card_bg));
        let _ = FillRect(memory, &RECT { left: 0, top: 0, right: size.cx, bottom: size.cy }, brush);
        let _ = DeleteObject(brush.into());
        SetBkMode(memory, TRANSPARENT);
        let left = margin + s(PAD_X);
        let right = margin + card_w - s(PAD_X);
        for (index, (reading, state, level)) in rows.iter().enumerate() {
            let top = margin + s(PAD_Y) + s(ROW) * index as i32;
            let middle = top + s(ROW) / 2;
            // Asleep or disconnected devices fade as a whole (name, state, battery).
            let dim = reading.asleep || !reading.connected;
            let ink = if dim { palette.text_muted } else { palette.text };
            icons::draw_device(memory, reading.icon(), left, middle - s(ICON) / 2, s(ICON), COLORREF(ink));
            let text_left = left + s(ICON) + s(GAP);
            let text_right = right - right_w - s(CLUSTER_GAP);
            // Text placed by its ink, like the flyout rows, so it sits level with the icon.
            if state.is_empty() {
                let _ = SelectObject(memory, name_font.into());
                draw_line(memory, name_font, ink, &reading.name, text_left, ui_fonts::cap_centered_y(memory, middle), text_right, DT_LEFT);
            } else {
                let (name_y, state_y, _) = ui_fonts::two_lines(memory, name_font, state_font, middle, s(PITCH));
                draw_line(memory, name_font, ink, &reading.name, text_left, name_y, text_right, DT_LEFT);
                draw_line(
                    memory,
                    state_font,
                    if dim { palette.text_muted } else { palette.text_secondary },
                    state,
                    text_left,
                    state_y,
                    text_right,
                    DT_LEFT,
                );
            }
            let level_color = if dim { ink } else { theme::level_rgb(reading.percent, reading.charging, light).map(bgr).unwrap_or(ink) };
            // While charging the charge takes the accent green.
            let charge = if !dim && reading.charging { bgr(theme::bolt_rgb(light)) } else { level_color };
            let _ = SelectObject(memory, level_font.into());
            draw_line(memory, level_font, level_color, level, right - level_w, ui_fonts::cap_centered_y(memory, middle), right, DT_RIGHT);
            let mut badge_x = right - right_w;
            for (icon, muted) in &badges[index] {
                // Muted: red, as in the flyout. Not allowed: grey.
                let ink = if *muted { COLORREF(bgr(theme::critical_rgb())) } else { COLORREF(palette.text_secondary) };
                icons::draw(memory, *icon, badge_x, middle - s(BADGE) / 2, s(BADGE), ink);
                icons::strike(memory, badge_x, middle - s(BADGE) / 2, s(BADGE), ink, card_bg);
                badge_x += s(BADGE) + s(LEVEL_GAP);
            }
            gearbar::battery::draw(
                memory,
                reading.percent,
                reading.charging,
                level_inside,
                right - level_w - battery_w,
                middle,
                dpi,
                COLORREF(ink),
                COLORREF(charge),
            );
        }
        let _ = GdiFlush();
        let pixels = std::slice::from_raw_parts_mut(bits.cast::<u32>(), (size.cx * size.cy) as usize);
        let border = palette.border;
        finish_pixels(pixels, size.cx, size.cy, margin as f32, s(RADIUS) as f32, border, if light { 0.10 } else { 0.30 });
        let _ = DeleteObject(name_font.into());
        let _ = DeleteObject(state_font.into());
        let _ = DeleteObject(level_font.into());
        Some((bitmap, previous, size))
    }
}

/// Headphones / microphone that are muted (true) or not allowed in Windows (false), shown struck out.
fn off_badges(sound: Option<&audio::DeviceAudio>, device_icon: Icon) -> Vec<(Icon, bool)> {
    let Some(sound) = sound else { return Vec::new() };
    // Not allowed wins: a disallowed endpoint can't be unmuted from here anyway.
    let off = |state: Option<audio::FlowState>| {
        state.and_then(|f| {
            if f.disallowed {
                Some(false)
            } else if f.muted == Some(true) {
                Some(true)
            } else {
                None
            }
        })
    };
    let mut out = Vec::new();
    if let Some(muted) = off(sound.output) {
        // The device's own picture: earbuds, a headset or a speaker.
        out.push((device_icon.sound_output(), muted));
    }
    if let Some(muted) = off(sound.input) {
        out.push((Icon::Microphone, muted));
    }
    out
}

fn present(card: &Card, at: POINT, alpha: u8) {
    LAST_AT.set(at);
    unsafe {
        let screen = GetDC(None);
        let blend =
            BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: alpha, AlphaFormat: AC_SRC_ALPHA as u8 };
        let _ = UpdateLayeredWindow(
            card.window,
            Some(screen),
            Some(&at),
            Some(&card.size),
            Some(card.memory),
            Some(&POINT::default()),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        );
        let _ = ReleaseDC(None, screen);
    }
}

fn release(card: &mut Card) {
    unsafe {
        if !card.memory.is_invalid() {
            let _ = SelectObject(card.memory, card.previous);
            let _ = DeleteObject(card.bitmap.into());
            let _ = DeleteDC(card.memory);
            card.memory = HDC::default();
        }
    }
}

/// Where the card goes for a strip at `strip` (screen rectangle) on the taskbar `taskbar`: beside
/// the taskbar on the screen side, centred on the strip, kept on the monitor. Also the offset it
/// rises from.
fn placement(strip: RECT, taskbar: RECT, size: SIZE, dpi: i32) -> (POINT, POINT) {
    let s = |v: i32| dpi::scaled(v, dpi);
    let margin = s(SHADOW);
    let gap = s(OFFSET);
    let rise = s(RISE);
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    let center = POINT { x: (strip.left + strip.right) / 2, y: (strip.top + strip.bottom) / 2 };
    let monitor = unsafe { MonitorFromPoint(center, MONITOR_DEFAULTTONEAREST) };
    let screen = if unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() { info.rcMonitor } else { taskbar };
    let vertical = taskbar.bottom - taskbar.top > taskbar.right - taskbar.left;
    let (at, from) = if vertical {
        let y = (center.y - size.cy / 2).clamp(screen.top - margin, screen.bottom - size.cy + margin);
        if taskbar.left > (screen.left + screen.right) / 2 {
            (POINT { x: taskbar.left - gap - size.cx + margin, y }, POINT { x: rise, y: 0 })
        } else {
            (POINT { x: taskbar.right + gap - margin, y }, POINT { x: -rise, y: 0 })
        }
    } else {
        let x = (center.x - size.cx / 2).clamp(screen.left + gap - margin, screen.right - gap - size.cx + margin);
        if taskbar.top > (screen.top + screen.bottom) / 2 {
            (POINT { x, y: taskbar.top - gap - size.cy + margin }, POINT { x: 0, y: rise })
        } else {
            (POINT { x, y: taskbar.bottom + gap - margin }, POINT { x: 0, y: -rise })
        }
    };
    (at, from)
}

/// Show the card for the strip window `owner` (or update it in place when it is already shown).
/// `anchor` is the screen rectangle the card is centred on: the hovered device's cell, or the
/// whole strip; `key` names that device (None when the card lists every device).
pub fn show(owner: HWND, taskbar: HWND, readings: &[DeviceStatus], anchor: RECT, key: Option<String>) {
    if readings.is_empty() {
        hide();
        return;
    }
    let strip = anchor;
    let mut bar = RECT::default();
    unsafe {
        if GetWindowRect(taskbar, &mut bar).is_err() {
            return;
        }
    }
    let center = POINT { x: (strip.left + strip.right) / 2, y: (strip.top + strip.bottom) / 2 };
    let dpi = dpi::effective_at_point(center);
    CARD.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.is_none() {
            let Some(window) = window() else { return };
            *slot = Some(Card {
                window,
                owner,
                memory: HDC::default(),
                bitmap: HBITMAP::default(),
                previous: HGDIOBJ::default(),
                size: SIZE::default(),
                at: POINT::default(),
                from: POINT::default(),
                shown: false,
                key: None,
            });
        }
        let card = slot.as_mut().unwrap();
        release(card);
        unsafe {
            let screen = GetDC(None);
            card.memory = CreateCompatibleDC(Some(screen));
            let _ = ReleaseDC(None, screen);
        }
        let Some((bitmap, previous, size)) = paint(card.memory, readings, dpi) else { return };
        (card.bitmap, card.previous, card.size) = (bitmap, previous, size);
        let (at, from) = placement(strip, bar, size, dpi);
        let again = card.shown && card.owner == owner;
        let switching = again && card.key != key;
        (card.owner, card.at, card.from, card.shown, card.key) = (owner, at, from, true, key);
        let window = card.window;
        if switching {
            // Another device: glide over to it, the way taskbar previews follow the pointer.
            let start = LAST_AT.get();
            present(card, start, 255);
            drop(slot);
            anim::run(
                window,
                SWITCH_MS,
                move |progress| {
                    let eased = anim::decelerate(progress);
                    CARD.with(|slot| {
                        if let Some(card) = slot.borrow().as_ref().filter(|card| card.window == window && card.shown) {
                            let at = POINT {
                                x: start.x + ((card.at.x - start.x) as f32 * eased).round() as i32,
                                y: start.y + ((card.at.y - start.y) as f32 * eased).round() as i32,
                            };
                            present(card, at, 255);
                        }
                    });
                },
                || {},
            );
            return;
        }
        if again {
            anim::cancel(window);
            present(card, at, 255);
            return;
        }
        unsafe {
            present(card, POINT { x: at.x + from.x, y: at.y + from.y }, 0);
            let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
            let _ = SetWindowPos(window, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
        drop(slot);
        anim::run(
            window,
            SHOW_MS,
            move |progress| {
                let eased = anim::decelerate(progress);
                CARD.with(|slot| {
                    if let Some(card) = slot.borrow().as_ref().filter(|card| card.window == window && card.shown) {
                        let rest = 1.0 - eased;
                        let at = POINT {
                            x: card.at.x + (card.from.x as f32 * rest).round() as i32,
                            y: card.at.y + (card.from.y as f32 * rest).round() as i32,
                        };
                        present(card, at, (255.0 * eased).round() as u8);
                    }
                });
            },
            || {},
        );
    });
}

/// Fade the card out (no-op when it is not shown).
pub fn hide() {
    let Some(window) = CARD.with(|slot| {
        let mut slot = slot.borrow_mut();
        let card = slot.as_mut().filter(|card| card.shown)?;
        card.shown = false;
        Some(card.window)
    }) else {
        return;
    };
    let start = LAST_AT.get();
    anim::run(
        window,
        HIDE_MS,
        move |progress| {
            CARD.with(|slot| {
                if let Some(card) = slot.borrow().as_ref().filter(|card| card.window == window && !card.shown) {
                    // Sink back towards the taskbar while fading, from wherever it was.
                    let eased = anim::accelerate(progress);
                    let at = POINT {
                        x: start.x + (card.from.x as f32 * 0.5 * eased).round() as i32,
                        y: start.y + (card.from.y as f32 * 0.5 * eased).round() as i32,
                    };
                    present(card, at, (255.0 * (1.0 - progress)).round() as u8);
                }
            });
        },
        move || {
            CARD.with(|slot| {
                if let Some(card) = slot.borrow_mut().as_mut().filter(|card| card.window == window && !card.shown) {
                    unsafe {
                        let _ = ShowWindow(window, SW_HIDE);
                    }
                    release(card);
                }
            });
        },
    );
}

/// Whether the card is shown for the strip window `owner`.
pub fn shown_for(owner: HWND) -> bool {
    CARD.with(|slot| slot.borrow().as_ref().is_some_and(|card| card.shown && card.owner == owner))
}

/// The device the card shown for `owner` is about: `None` when the card is not shown there,
/// `Some(None)` when it lists every device.
pub fn shown_key(owner: HWND) -> Option<Option<String>> {
    CARD.with(|slot| slot.borrow().as_ref().filter(|card| card.shown && card.owner == owner).map(|card| card.key.clone()))
}

#[cfg(test)]
mod tests {
    #[test]
    fn muted_or_disallowed_sound_is_badged() {
        use gearbar::audio_endpoints::{DeviceAudio, FlowState};
        use gearbar::device::DeviceKind;
        let on = FlowState { disallowed: false, live: true, muted: Some(false) };
        assert!(off_badges(None, DeviceKind::Headset.icon()).is_empty());
        assert!(off_badges(Some(&DeviceAudio { output: Some(on), input: Some(on) }), DeviceKind::Headset.icon()).is_empty());
        let muted_mic = DeviceAudio { output: Some(on), input: Some(FlowState { muted: Some(true), ..on }) };
        assert_eq!(off_badges(Some(&muted_mic), DeviceKind::Headset.icon()), vec![(Icon::Microphone, true)]);
        let not_allowed = DeviceAudio {
            output: Some(FlowState { muted: Some(true), ..on }),
            input: Some(FlowState { disallowed: true, live: false, muted: None }),
        };
        assert_eq!(off_badges(Some(&not_allowed), DeviceKind::Headset.icon()), vec![(Icon::Headset, true), (Icon::Microphone, false)]);
        assert_eq!(off_badges(Some(&not_allowed), DeviceKind::Earbuds.icon()), vec![(Icon::Earbuds, true), (Icon::Microphone, false)]);
    }

    use super::*;
    use gearbar::device::DeviceKind;

    /// Renders the card for one device over a grey backdrop (dark and light, 150 %); see
    /// `render_test` to look at it.
    #[test]
    fn card_renders() {
        let reading = DeviceStatus {
            name: "Razer Kraken V4".into(),
            key: "k".into(),
            kind: DeviceKind::Headset,
            percent: 64,
            charging: true,
            via: "2.4 GHz receiver".into(),
            ..Default::default()
        };
        for light in [false, true] {
            theme::set_light(light);
            unsafe {
                let memory = CreateCompatibleDC(None);
                let (bitmap, previous, size) = paint(memory, std::slice::from_ref(&reading), 144).unwrap();
                let mut info = BITMAPINFO {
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
                let mut pixels = vec![0u8; (size.cx * size.cy * 4) as usize];
                SelectObject(memory, previous);
                GetDIBits(memory, bitmap, 0, size.cy as u32, Some(pixels.as_mut_ptr().cast()), &mut info, DIB_RGB_COLORS);
                // Premultiplied over a mid grey, like a desktop behind the card.
                for px in pixels.chunks_mut(4) {
                    let rest = 255 - u32::from(px[3]);
                    for c in &mut px[..3] {
                        *c = (u32::from(*c) + 128 * rest / 255).min(255) as u8;
                    }
                    px[3] = 255;
                }
                crate::render_test::save(&format!("card-{}", if light { "light" } else { "dark" }), size.cx, size.cy, &pixels);
                let _ = DeleteObject(bitmap.into());
                let _ = DeleteDC(memory);
            }
        }
        theme::set_light(false);
    }

    #[test]
    fn rounded_distance_is_negative_inside_and_zero_on_the_edge() {
        let rect = (10.0, 10.0, 110.0, 60.0);
        assert!(rounded_distance(60.0, 35.0, rect, 8.0) < -20.0);
        assert!(rounded_distance(10.0, 35.0, rect, 8.0).abs() < 0.01);
        assert!(rounded_distance(0.0, 35.0, rect, 8.0) > 9.0);
        // The corner is cut: the rectangle's corner point lies outside the rounded one.
        assert!(rounded_distance(10.5, 10.5, rect, 8.0) > 0.0);
    }

    #[test]
    fn finished_pixels_are_premultiplied_with_a_shadow_outside() {
        let (w, h) = (40, 30);
        let mut pixels = vec![0x00ff_ffffu32; (w * h) as usize];
        finish_pixels(&mut pixels, w, h, 8.0, 4.0, 0x0080_8080, 0.3);
        let center = pixels[(15 * w + 20) as usize];
        assert_eq!(center >> 24, 255);
        assert_eq!(center & 0xff, 255);
        let corner = pixels[0];
        assert!(corner >> 24 < 40, "far corner is nearly clear");
        let below = pixels[((h - 5) * w + 20) as usize];
        assert!(below >> 24 > 0, "shadow under the card");
        assert_eq!(below & 0x00ff_ffff, 0, "shadow is black, premultiplied");
    }
}
