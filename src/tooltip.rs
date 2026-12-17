//! GearBar's tooltip: a small card in the style of our windows (their surface, border, rounded
//! corners and soft shadow, like the taskbar hover card) instead of the system tooltip. It comes
//! after the pointer has rested on a target for a moment and follows the common motion rule
//! (see `anim`). A per-pixel-alpha layered window: it never takes focus and lets clicks through.
use std::cell::{Cell, RefCell};

use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

use gearbar::{ui_fonts, util::wide};

use crate::{anim, dpi, theme};

const CLASS: windows::core::PCWSTR = w!("GearBarTooltip");
/// Room around the card for its shadow, the card's padding and corners (96-dpi pixels).
const SHADOW: i32 = 12;
const PAD_X: i32 = 8;
const PAD_Y: i32 = 6;
const RADIUS: i32 = 4;
const FONT: i32 = 12;
/// Widest text line before it wraps.
const MAX_TEXT: i32 = 320;
/// Between the target and the card.
const GAP: i32 = 4;
/// How long the pointer rests on a target before its tip shows.
const DELAY_MS: u32 = 400;

/// What a tip is for: the window, the target's screen rectangle and the text.
#[derive(Clone, PartialEq)]
struct Target {
    owner: isize,
    rect: RECT,
    text: String,
}

struct Tip {
    window: HWND,
    memory: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    size: SIZE,
    at: POINT,
    /// Where it glides in from, relative to `at`.
    from: POINT,
    shown: Option<Target>,
}

thread_local! {
    static TIP: RefCell<Option<Tip>> = const { RefCell::new(None) };
    static PENDING: RefCell<Option<Target>> = const { RefCell::new(None) };
    static TIMER: Cell<usize> = const { Cell::new(0) };
}

unsafe extern "system" fn tip_proc(
    window: HWND,
    message: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    unsafe {
        match message {
            WM_NCHITTEST => windows::Win32::Foundation::LRESULT(HTTRANSPARENT as isize),
            WM_MOUSEACTIVATE => windows::Win32::Foundation::LRESULT(MA_NOACTIVATE as isize),
            _ => DefWindowProcW(window, message, wparam, lparam),
        }
    }
}

fn create_window() -> Option<HWND> {
    unsafe {
        let instance = GetModuleHandleW(None).ok()?;
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(tip_proc),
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

/// The pointer is over `target` (screen rectangle and text) of `owner`, or over no target. A new
/// target's tip shows after a short rest; leaving it hides the tip.
pub fn track(owner: HWND, target: Option<(RECT, String)>) {
    let target = target.filter(|(_, text)| !text.is_empty()).map(|(rect, text)| Target { owner: owner.0 as isize, rect, text });
    let shown = TIP.with(|tip| tip.borrow().as_ref().and_then(|tip| tip.shown.clone()));
    let pending = PENDING.with(|pending| pending.borrow().clone());
    if target.is_some() && (target == shown || target == pending) {
        return;
    }
    hide();
    if let Some(target) = target {
        PENDING.with(|pending| *pending.borrow_mut() = Some(target));
        TIMER.set(unsafe { SetTimer(None, 0, DELAY_MS, Some(fire)) });
    }
}

unsafe extern "system" fn fire(_: HWND, _: u32, _: usize, _: u32) {
    stop_timer();
    if let Some(target) = PENDING.with(|pending| pending.borrow_mut().take()) {
        show(target);
    }
}

fn stop_timer() {
    let timer = TIMER.replace(0);
    if timer != 0 {
        unsafe {
            let _ = KillTimer(None, timer);
        }
    }
}

/// Hide the tip (fading out) and forget a pending one.
pub fn hide() {
    stop_timer();
    PENDING.with(|pending| *pending.borrow_mut() = None);
    let Some((window, start, from)) = TIP.with(|tip| {
        let mut tip = tip.borrow_mut();
        let tip = tip.as_mut()?;
        tip.shown.take()?;
        Some((tip.window, tip.at, tip.from))
    }) else {
        return;
    };
    anim::run(
        window,
        anim::CLOSE_MS,
        move |progress| {
            TIP.with(|tip| {
                if let Some(tip) = tip.borrow().as_ref().filter(|tip| tip.window == window && tip.shown.is_none()) {
                    let eased = anim::accelerate(progress);
                    let at = POINT {
                        x: start.x + (from.x as f32 * 0.5 * eased).round() as i32,
                        y: start.y + (from.y as f32 * 0.5 * eased).round() as i32,
                    };
                    present(tip, at, (255.0 * (1.0 - progress)).round() as u8);
                }
            });
        },
        move || {
            TIP.with(|tip| {
                if let Some(tip) = tip.borrow_mut().as_mut().filter(|tip| tip.window == window && tip.shown.is_none()) {
                    unsafe {
                        let _ = ShowWindow(window, SW_HIDE);
                    }
                    release(tip);
                }
            });
        },
    );
}

fn present(tip: &Tip, at: POINT, alpha: u8) {
    unsafe {
        let screen = GetDC(None);
        let blend =
            BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: alpha, AlphaFormat: AC_SRC_ALPHA as u8 };
        let _ = UpdateLayeredWindow(
            tip.window,
            Some(screen),
            Some(&at),
            Some(&tip.size),
            Some(tip.memory),
            Some(&POINT::default()),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        );
        let _ = ReleaseDC(None, screen);
    }
}

fn release(tip: &mut Tip) {
    unsafe {
        if !tip.memory.is_invalid() {
            let _ = SelectObject(tip.memory, tip.previous);
            let _ = DeleteObject(tip.bitmap.into());
            let _ = DeleteDC(tip.memory);
            tip.memory = HDC::default();
        }
    }
}

/// Paint the card for `text` into a new top-down DIB selected into `memory`.
fn paint(memory: HDC, text: &str, dpi: i32) -> Option<(HBITMAP, HGDIOBJ, SIZE)> {
    let s = |v: i32| dpi::scaled(v, dpi);
    let palette = theme::get();
    let font = ui_fonts::ui_regular(-s(FONT));
    unsafe {
        let _ = SelectObject(memory, font.into());
        let mut measure = RECT { left: 0, top: 0, right: s(MAX_TEXT), bottom: 0 };
        let mut buffer = wide(text);
        let _ = DrawTextW(memory, &mut buffer, &mut measure, DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX);
        let margin = s(SHADOW);
        let card = SIZE { cx: measure.right + 2 * s(PAD_X), cy: measure.bottom + 2 * s(PAD_Y) };
        let size = SIZE { cx: card.cx + 2 * margin, cy: card.cy + 2 * margin };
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
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let bitmap = CreateDIBSection(Some(memory), &info, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
        let previous = SelectObject(memory, bitmap.into());
        let brush = CreateSolidBrush(COLORREF(palette.bg));
        let _ = FillRect(memory, &RECT { left: 0, top: 0, right: size.cx, bottom: size.cy }, brush);
        let _ = DeleteObject(brush.into());
        let _ = SelectObject(memory, font.into());
        SetBkMode(memory, TRANSPARENT);
        SetTextColor(memory, COLORREF(palette.text));
        let mut rect = RECT {
            left: margin + s(PAD_X),
            top: margin + s(PAD_Y),
            right: margin + s(PAD_X) + measure.right,
            bottom: margin + s(PAD_Y) + measure.bottom,
        };
        let _ = DrawTextW(memory, &mut buffer, &mut rect, DT_WORDBREAK | DT_NOPREFIX);
        let _ = GdiFlush();
        let pixels = std::slice::from_raw_parts_mut(bits.cast::<u32>(), (size.cx * size.cy) as usize);
        crate::hover_card::finish_pixels(
            pixels,
            size.cx,
            size.cy,
            margin as f32,
            s(RADIUS) as f32,
            palette.border,
            if theme::is_light() { 0.10 } else { 0.30 },
        );
        let _ = DeleteObject(font.into());
        Some((bitmap, previous, size))
    }
}

/// Under the target, centred on it and kept on its monitor; above it when there is no room below.
/// Also the way it glides in from.
fn placement(target: RECT, size: SIZE, dpi: i32) -> (POINT, POINT) {
    let s = |v: i32| dpi::scaled(v, dpi);
    let margin = s(SHADOW);
    let center = POINT { x: (target.left + target.right) / 2, y: (target.top + target.bottom) / 2 };
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    let monitor = unsafe { MonitorFromPoint(center, MONITOR_DEFAULTTONEAREST) };
    let screen = if unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() { info.rcWork } else { target };
    let x = (center.x - size.cx / 2).clamp(screen.left - margin, screen.right - size.cx + margin);
    let below = target.bottom + s(GAP) - margin;
    let rise = s(anim::TOOLTIP_RISE);
    if below + size.cy - margin <= screen.bottom {
        (POINT { x, y: below }, POINT { x: 0, y: -rise })
    } else {
        (POINT { x, y: target.top - s(GAP) - size.cy + margin }, POINT { x: 0, y: rise })
    }
}

fn show(target: Target) {
    let center = POINT { x: (target.rect.left + target.rect.right) / 2, y: (target.rect.top + target.rect.bottom) / 2 };
    let dpi = dpi::effective_at_point(center);
    let window = TIP.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.is_none() {
            let window = create_window()?;
            *slot = Some(Tip {
                window,
                memory: HDC::default(),
                bitmap: HBITMAP::default(),
                previous: HGDIOBJ::default(),
                size: SIZE::default(),
                at: POINT::default(),
                from: POINT::default(),
                shown: None,
            });
        }
        let tip = slot.as_mut().unwrap();
        anim::cancel(tip.window);
        release(tip);
        unsafe {
            let screen = GetDC(None);
            tip.memory = CreateCompatibleDC(Some(screen));
            let _ = ReleaseDC(None, screen);
        }
        let (bitmap, previous, size) = paint(tip.memory, &target.text, dpi)?;
        (tip.bitmap, tip.previous, tip.size) = (bitmap, previous, size);
        (tip.at, tip.from) = placement(target.rect, size, dpi);
        tip.shown = Some(target);
        present(tip, POINT { x: tip.at.x + tip.from.x, y: tip.at.y + tip.from.y }, 0);
        unsafe {
            let _ = ShowWindow(tip.window, SW_SHOWNOACTIVATE);
            let _ = SetWindowPos(tip.window, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
        Some(tip.window)
    });
    let Some(window) = window else { return };
    anim::run(
        window,
        anim::OPEN_MS,
        move |progress| {
            TIP.with(|tip| {
                if let Some(tip) = tip.borrow().as_ref().filter(|tip| tip.window == window && tip.shown.is_some()) {
                    let eased = anim::decelerate(progress);
                    let rest = 1.0 - eased;
                    let at = POINT {
                        x: tip.at.x + (tip.from.x as f32 * rest).round() as i32,
                        y: tip.at.y + (tip.from.y as f32 * rest).round() as i32,
                    };
                    // The opacity arrives before the movement settles, as in `anim::fade_in`.
                    present(tip, at, (255.0 * anim::decelerate((progress * 1.6).min(1.0))).round() as u8);
                }
            });
        },
        || {},
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Renders a tip over a grey backdrop (dark and light, 150 %); see `render_test`.
    #[test]
    fn tip_renders() {
        for light in [false, true] {
            theme::set_light(light);
            unsafe {
                let memory = CreateCompatibleDC(None);
                let (bitmap, previous, size) = paint(memory, "Hide from taskbar", 144).unwrap();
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
                for px in pixels.chunks_mut(4) {
                    let rest = 255 - u32::from(px[3]);
                    for c in &mut px[..3] {
                        *c = (u32::from(*c) + 128 * rest / 255).min(255) as u8;
                    }
                    px[3] = 255;
                }
                crate::render_test::save(&format!("tooltip-{}", if light { "light" } else { "dark" }), size.cx, size.cy, &pixels);
                let _ = DeleteObject(bitmap.into());
                let _ = DeleteDC(memory);
            }
        }
        theme::set_light(false);
    }
}
