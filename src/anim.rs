//! Small window animations in the manner of Windows 11: popups slide in with a decelerating curve,
//! hover cards fade. Frames follow the display's refresh (a helper thread waits for each vertical
//! blank of the monitor under the pointer) only while something moves, and are skipped entirely
//! when Windows' "Animation effects" setting is off.
use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::COLORREF;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Foundation::{LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1, IDXGIOutput};
use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GetCursorPos, HWND_MESSAGE, PostMessageW, RegisterClassW, WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP,
    WNDCLASSW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetWindowLongPtrW, GetWindowRect, IsWindow, KillTimer, LWA_ALPHA, SPI_GETCLIENTAREAANIMATION, SWP_NOACTIVATE, SWP_NOSIZE,
    SWP_NOZORDER, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SetLayeredWindowAttributes, SetTimer, SetWindowLongPtrW, SetWindowPos,
    SystemParametersInfoW, WS_EX_LAYERED, WS_EX_TRANSPARENT,
};
use windows::core::{BOOL, w};

// The one rule every GearBar window follows (Windows 11 motion):
// - opening: `fade_in` before the window is shown — it fades in while gliding a short way into
//   place, OPEN_MS long on a decelerating curve;
// - closing: `fade_out` instead of destroying it — it fades out gliding on, CLOSE_MS long on an
//   accelerating curve, and is destroyed after.
// How far it glides (96-dpi pixels) depends on what it is:
// - windows (settings, charge history, dialogs) rise WINDOW_RISE and sink WINDOW_SINK;
// - popups of the taskbar (the flyout) rise POPUP_RISE out of it and sink back half that;
// - toasts come TOAST_SHIFT in from the screen edge and leave a third of it back that way;
// - tooltips (and the taskbar hover card) glide only a few pixels: TOOLTIP_RISE.
// `fade_in` leaves the window layered, so `fade_out` fades the picture it has: it needs no repaint
// (a dialog may already have dropped its state by then).

/// Windows' durations: a flyout opens in about 250 ms.
pub const OPEN_MS: u64 = 250;
/// Dismissing is quicker than opening, as in Windows.
pub const CLOSE_MS: u64 = 150;
pub const WINDOW_RISE: i32 = 16;
pub const WINDOW_SINK: i32 = 8;
pub const POPUP_RISE: i32 = 40;
pub const TOAST_SHIFT: i32 = 48;
pub const TOOLTIP_RISE: i32 = 4;

type Frame = Box<dyn Fn(f32)>;

struct Animation {
    window: HWND,
    /// Stops when `window` is destroyed. Off for animations keyed by a made-up id (`run_keyed`),
    /// which no window backs.
    bound: bool,
    start: Instant,
    duration: Duration,
    frame: Frame,
    done: Option<Box<dyn FnOnce()>>,
}

thread_local! {
    static RUNNING: RefCell<Vec<Animation>> = const { RefCell::new(Vec::new()) };
    static TIMER: Cell<usize> = const { Cell::new(0) };
}

/// Whether the user lets Windows animate ("Animation effects" in Accessibility > Visual effects).
pub fn enabled() -> bool {
    let mut on = BOOL(1);
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&mut on as *mut BOOL).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
    }
    on.as_bool()
}

/// The decelerating curve of Windows' entrance animations (fast start, long soft landing).
pub fn decelerate(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(4)
}

/// The accelerating curve of Windows' exit animations (soft start, quick finish).
pub fn accelerate(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * t
}

/// Run `frame(progress)` for `ms` milliseconds (progress 0 → 1, linear; the caller picks a curve),
/// replacing any animation of `window`. `done` runs after the last frame. Without animations the
/// last frame and `done` run at once.
pub fn run(window: HWND, ms: u64, frame: impl Fn(f32) + 'static, done: impl FnOnce() + 'static) {
    start(window, true, ms, frame, done);
}

/// Like `run`, for an animation inside a window (a section folding, a list unfolding) keyed by a
/// made-up `id`, so it never cancels the window's own fade. It runs to the end whatever `id` is:
/// `frame` and `done` check themselves whether their window is still there.
pub fn run_keyed(id: HWND, ms: u64, frame: impl Fn(f32) + 'static, done: impl FnOnce() + 'static) {
    start(id, false, ms, frame, done);
}

fn start(window: HWND, bound: bool, ms: u64, frame: impl Fn(f32) + 'static, done: impl FnOnce() + 'static) {
    cancel(window);
    if !enabled() || ms == 0 {
        frame(1.0);
        done();
        return;
    }
    frame(0.0);
    RUNNING.with(|running| {
        running.borrow_mut().push(Animation {
            window,
            bound,
            start: Instant::now(),
            duration: Duration::from_millis(ms),
            frame: Box::new(frame),
            done: Some(Box::new(done)),
        })
    });
    drive();
}

/// The message the frame thread posts to `sink` at each vertical blank.
const WM_FRAME: u32 = WM_APP + 0x1A0;

/// Set while a frame message is queued and not yet handled, so a slow frame never piles them up.
static PENDING: AtomicBool = AtomicBool::new(false);

/// The frame thread's order: the sink window to tick while animations run, `None` to rest.
fn order() -> &'static (Mutex<Option<isize>>, Condvar) {
    static ORDER: OnceLock<(Mutex<Option<isize>>, Condvar)> = OnceLock::new();
    ORDER.get_or_init(|| (Mutex::new(None), Condvar::new()))
}

/// Starts the frames. Without the sink window (it could not be made), a 15 ms thread timer.
fn drive() {
    if TIMER.get() != 0 {
        return;
    }
    let sink = sink();
    if sink.is_invalid() {
        TIMER.set(unsafe { SetTimer(None, 0, 15, Some(tick)) });
        return;
    }
    TIMER.set(usize::MAX);
    static THREAD: OnceLock<()> = OnceLock::new();
    THREAD.get_or_init(|| {
        std::thread::spawn(frame_thread);
    });
    let (slot, wake) = order();
    *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(sink.0 as isize);
    wake.notify_one();
}

/// Stops the frames when nothing moves.
fn rest() {
    match TIMER.replace(0) {
        0 => {}
        usize::MAX => *order().0.lock().unwrap_or_else(|e| e.into_inner()) = None,
        timer => unsafe {
            let _ = KillTimer(None, timer);
        },
    }
}

/// A message-only window of this thread that runs the frames the frame thread asks for.
fn sink() -> HWND {
    thread_local! {
        static SINK: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
    }
    if !SINK.get().is_invalid() {
        return SINK.get();
    }
    unsafe extern "system" fn sink_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if message == WM_FRAME {
            PENDING.store(false, Ordering::Release);
            unsafe { tick(window, 0, 0, 0) };
            return LRESULT(0);
        }
        unsafe { DefWindowProcW(window, message, wparam, lparam) }
    }
    unsafe {
        let class = WNDCLASSW { lpfnWndProc: Some(sink_proc), lpszClassName: w!("GearBarFrames"), ..Default::default() };
        RegisterClassW(&class);
        let window = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("GearBarFrames"),
            w!(""),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            None,
            None,
        )
        .unwrap_or_default();
        SINK.set(window);
        window
    }
}

/// Waits for each vertical blank of the monitor under the pointer and asks the sink for a frame:
/// the animations step exactly once per refresh, 60, 120 or 240 times a second. The frame is drawn
/// a few milliseconds into the refresh, after the compositor has taken the last one.
fn frame_thread() {
    let (slot, wake) = order();
    let mut factory: Option<IDXGIFactory1> = None;
    loop {
        {
            let mut sink = slot.lock().unwrap_or_else(|e| e.into_inner());
            while sink.is_none() {
                sink = wake.wait(sink).unwrap_or_else(|e| e.into_inner());
            }
        }
        let output = output_under_pointer(&mut factory);
        loop {
            let waited = output.as_ref().is_some_and(|output| unsafe { output.WaitForVBlank() }.is_ok());
            if !waited {
                std::thread::sleep(Duration::from_millis(8));
            }
            let Some(sink) = *slot.lock().unwrap_or_else(|e| e.into_inner()) else { break };
            if !PENDING.swap(true, Ordering::AcqRel)
                && unsafe { PostMessageW(Some(HWND(sink as *mut _)), WM_FRAME, WPARAM(0), LPARAM(0)) }.is_err()
            {
                PENDING.store(false, Ordering::Release);
            }
        }
    }
}

/// The display output the pointer is on (where the animated window is), else the first one.
fn output_under_pointer(factory: &mut Option<IDXGIFactory1>) -> Option<IDXGIOutput> {
    let mut point = POINT::default();
    let monitor = unsafe {
        let _ = GetCursorPos(&mut point);
        MonitorFromPoint(point, MONITOR_DEFAULTTOPRIMARY)
    };
    for attempt in 0..2 {
        if factory.is_none() || attempt == 1 {
            *factory = unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }.ok();
        }
        let dxgi = factory.as_ref()?;
        let mut first = None;
        let mut adapter_index = 0;
        while let Ok(adapter) = unsafe { dxgi.EnumAdapters1(adapter_index) } {
            adapter_index += 1;
            let mut output_index = 0;
            while let Ok(output) = unsafe { adapter.EnumOutputs(output_index) } {
                output_index += 1;
                if unsafe { output.GetDesc() }.is_ok_and(|desc| desc.Monitor == monitor) {
                    return Some(output);
                }
                first.get_or_insert(output);
            }
        }
        // A display change leaves an old factory listing the old outputs: retry with a new one.
        if first.is_some() || attempt == 1 {
            return first;
        }
    }
    None
}

/// Brings `window`'s animation to its end now.
pub fn finish(window: HWND) {
    let running = RUNNING.with(|running| {
        let mut running = running.borrow_mut();
        running.iter().position(|animation| animation.window == window).map(|index| running.remove(index))
    });
    if let Some(mut animation) = running {
        (animation.frame)(1.0);
        if let Some(done) = animation.done.take() {
            done();
        }
    }
}

/// Stop `window`'s animation where it is (its `done` does not run).
pub fn cancel(window: HWND) {
    RUNNING.with(|running| running.borrow_mut().retain(|animation| animation.window != window));
}

thread_local! {
    /// Windows that show their pictures through `UpdateLayeredWindow` (the flyout), with the
    /// opacity their fade is at. Their position, size and picture change in one step, which a
    /// window that paints cannot do: the compositor would show it moved or resized with the old
    /// picture for a frame.
    static LAYERED: RefCell<std::collections::HashMap<isize, u8>> = RefCell::new(std::collections::HashMap::new());
}

/// Lets `window` show its pictures through `UpdateLayeredWindow` (`on`) or by painting. The
/// window procedure presents with `present_layered` while it is on.
pub fn layered_updates(window: HWND, on: bool) {
    LAYERED.with(|layered| {
        let mut layered = layered.borrow_mut();
        if on {
            layered.entry(window.0 as isize).or_insert(255);
        } else {
            layered.remove(&(window.0 as isize));
        }
    });
}

/// The opacity of a window under `layered_updates`; `None` for the others.
pub fn layered_opacity(window: HWND) -> Option<u8> {
    LAYERED.with(|layered| layered.borrow().get(&(window.0 as isize)).copied())
}

/// Shows `memory` (a premultiplied `width`×`height` picture) as `window`'s picture, at `at` when
/// given, at the opacity its fade is at.
pub fn present_layered(window: HWND, memory: windows::Win32::Graphics::Gdi::HDC, at: Option<POINT>, width: i32, height: i32) {
    use windows::Win32::Graphics::Gdi::{AC_SRC_ALPHA, AC_SRC_OVER, BLENDFUNCTION};
    use windows::Win32::UI::WindowsAndMessaging::{ULW_ALPHA, UpdateLayeredWindow};
    let alpha = layered_opacity(window).unwrap_or(255);
    let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: alpha, AlphaFormat: AC_SRC_ALPHA as u8 };
    unsafe {
        let _ = UpdateLayeredWindow(
            window,
            None,
            at.as_ref().map(|p| p as *const POINT),
            Some(&windows::Win32::Foundation::SIZE { cx: width, cy: height }),
            Some(memory),
            Some(&POINT::default()),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        );
    }
    crate::acrylic::follow(window);
}

/// Makes `window` a layered window with constant `alpha`. The DWM acrylic and rounded corners stay
/// as they are (a layered window at 255 looks the same), so the style can stay on afterwards.
fn set_alpha(window: HWND, alpha: u8, click_through: bool) {
    crate::acrylic::set_opacity(window, alpha);
    unsafe {
        let ex = GetWindowLongPtrW(window, GWL_EXSTYLE);
        let mut wanted = ex | WS_EX_LAYERED.0 as isize;
        if click_through {
            wanted |= WS_EX_TRANSPARENT.0 as isize;
        }
        if wanted != ex {
            SetWindowLongPtrW(window, GWL_EXSTYLE, wanted);
        }
        if layered_opacity(window).is_some() {
            // The picture stays; only its opacity changes.
            LAYERED.with(|layered| {
                layered.borrow_mut().insert(window.0 as isize, alpha);
            });
            use windows::Win32::Graphics::Gdi::{AC_SRC_ALPHA, AC_SRC_OVER, BLENDFUNCTION};
            use windows::Win32::UI::WindowsAndMessaging::{ULW_ALPHA, UpdateLayeredWindow};
            let blend =
                BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: alpha, AlphaFormat: AC_SRC_ALPHA as u8 };
            let _ = UpdateLayeredWindow(window, None, None, None, None, None, COLORREF(0), Some(&blend), ULW_ALPHA);
            return;
        }
        let _ = SetLayeredWindowAttributes(window, COLORREF(0), alpha, LWA_ALPHA);
    }
}

/// Fade `window` in while it slides from `(dx, dy)` away into the place it has. Call it before
/// showing the window, so it never appears at full opacity first.
pub fn fade_in(window: HWND, dx: i32, dy: i32) {
    let mut rect = RECT::default();
    if unsafe { GetWindowRect(window, &mut rect) }.is_err() {
        return;
    }
    let (x, y) = (rect.left, rect.top);
    run(
        window,
        OPEN_MS,
        move |progress| {
            let rest = 1.0 - decelerate(progress);
            // The opacity arrives well before the movement settles, like the system flyouts.
            let alpha = (255.0 * decelerate((progress * 1.6).min(1.0))).round() as u8;
            set_alpha(window, alpha, false);
            unsafe {
                let _ = SetWindowPos(
                    window,
                    None,
                    x + (dx as f32 * rest).round() as i32,
                    y + (dy as f32 * rest).round() as i32,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        },
        || {},
    );
}

/// Fade `window` out while it moves `(dx, dy)` away, then run `done` (which normally destroys it).
/// Clicks pass through the fading window to whatever is below.
pub fn fade_out(window: HWND, dx: i32, dy: i32, done: impl FnOnce() + 'static) {
    let mut rect = RECT::default();
    if unsafe { GetWindowRect(window, &mut rect) }.is_err() {
        done();
        return;
    }
    let (x, y) = (rect.left, rect.top);
    run(
        window,
        CLOSE_MS,
        move |progress| {
            let eased = accelerate(progress);
            set_alpha(window, (255.0 * (1.0 - eased)).round() as u8, true);
            unsafe {
                let _ = SetWindowPos(
                    window,
                    None,
                    x + (dx as f32 * eased).round() as i32,
                    y + (dy as f32 * eased).round() as i32,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        },
        done,
    );
}

unsafe extern "system" fn tick(_: HWND, _: u32, _: usize, _: u32) {
    let now = Instant::now();
    // Frames may start other animations or cancel these: work on a detached list.
    let mut running = RUNNING.with(|running| std::mem::take(&mut *running.borrow_mut()));
    let mut finished = Vec::new();
    running.retain_mut(|animation| {
        if animation.bound && !unsafe { IsWindow(Some(animation.window)) }.as_bool() {
            return false;
        }
        let progress = (now - animation.start).as_secs_f32() / animation.duration.as_secs_f32();
        (animation.frame)(progress.min(1.0));
        if progress >= 1.0 {
            finished.extend(animation.done.take());
            false
        } else {
            true
        }
    });
    RUNNING.with(|slot| {
        let mut slot = slot.borrow_mut();
        // Keep animations added meanwhile; drop the old one of a window that got a new one.
        let replaced: Vec<HWND> = slot.iter().map(|animation| animation.window).collect();
        running.retain(|animation| !replaced.contains(&animation.window));
        running.append(&mut slot);
        *slot = running;
        if slot.is_empty() {
            rest();
        }
    });
    for done in finished {
        done();
    }
}

#[cfg(test)]
mod tests {
    use super::{accelerate, decelerate, run, run_keyed, tick};
    use std::{cell::Cell, rc::Rc};
    use windows::Win32::Foundation::HWND;

    /// A fold keyed by a made-up id runs to its end; one bound to a window that does not exist
    /// stops (without its `done`).
    #[test]
    fn keyed_animation_runs_without_a_window() {
        let (keyed, bound) = (HWND(0xF0F0 as *mut _), HWND(0xF0F1 as *mut _));
        let (keyed_done, bound_done, last) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(false)), Rc::new(Cell::new(-1.0f32)));
        let (d, l) = (keyed_done.clone(), last.clone());
        run_keyed(keyed, 1, move |t| l.set(t), move || d.set(true));
        let d = bound_done.clone();
        run(bound, 1, |_| {}, move || d.set(true));
        std::thread::sleep(std::time::Duration::from_millis(5));
        unsafe { tick(HWND::default(), 0, 0, 0) };
        assert!(keyed_done.get());
        assert_eq!(last.get(), 1.0);
        // With animations off in Windows, `run` finishes at once; otherwise the dead window stops it.
        if super::enabled() {
            assert!(!bound_done.get());
        }
    }

    /// How many frames a second the animations get: the refresh rate of the display under the
    /// pointer. A message-only window, nothing shows.
    #[test]
    #[ignore]
    fn frames_follow_the_display() {
        use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, GetMessageW, MSG, PostQuitMessage};
        let (frames, gaps) = (Rc::new(Cell::new(0u32)), Rc::new(std::cell::RefCell::new(Vec::new())));
        let (f, g, last) = (frames.clone(), gaps.clone(), Rc::new(Cell::new(std::time::Instant::now())));
        run_keyed(
            HWND(0xF0F2 as *mut _),
            1000,
            move |_| {
                f.set(f.get() + 1);
                g.borrow_mut().push(last.replace(std::time::Instant::now()).elapsed().as_secs_f32() * 1000.0);
            },
            || unsafe { PostQuitMessage(0) },
        );
        let mut message = MSG::default();
        while unsafe { GetMessageW(&mut message, None, 0, 0) }.as_bool() {
            unsafe { DispatchMessageW(&message) };
        }
        let mut gaps = gaps.borrow().clone();
        gaps.remove(0);
        gaps.sort_by(f32::total_cmp);
        println!(
            "frames in 1 s: {}, gap median {:.2} ms, min {:.2}, max {:.2}",
            frames.get(),
            gaps[gaps.len() / 2],
            gaps[0],
            gaps[gaps.len() - 1]
        );
    }

    #[test]
    fn accelerate_starts_slowly_and_ends_at_one() {
        assert_eq!(accelerate(0.0), 0.0);
        assert_eq!(accelerate(1.0), 1.0);
        assert!(accelerate(0.5) < 0.2);
    }

    #[test]
    fn decelerate_runs_from_start_to_end_and_slows_down() {
        assert_eq!(decelerate(0.0), 0.0);
        assert_eq!(decelerate(1.0), 1.0);
        assert!(decelerate(0.5) > 0.9);
        assert!(decelerate(0.25) - decelerate(0.0) > decelerate(1.0) - decelerate(0.75));
    }
}
