//! UI DPI for GearBar.
//!
//! Prefer **Windows per-monitor DPI** (`PerMonitorV2` in `res/app.manifest`). When the OS
//! already scales a display (125%, 150%, …), that value wins for every surface that uses
//! [`effective_for_window`] / [`effective_at_point`] with [`crate::strip::scaled`].
//!
//! If Windows is left at **100%** on a high-res panel, a resolution fallback keeps UI
//! readable (same idea as typical Windows defaults):
//! - ~1080p → 100% (96 DPI)
//! - ~1440p (2K) → 125% (120 DPI) before high-res shrink
//! - ~2160p (4K) → 150% (144 DPI) before high-res shrink
//!
//! Effective DPI = `max(system DPI, resolution fallback)`. System scaling therefore still
//! wins whenever it is higher than the fallback (e.g. 4K at 200% → 192).
//!
//! On monitors whose shorter side is **above 1080**, that effective DPI is then reduced by
//! 25% (`max(96, dpi * 3 / 4)`) so 2K/4K UI stays closer to a comfortable 1080-sized look:
//! - ~1440p → ~100% (96)
//! - ~2160p → ~112.5% (108)

use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint, MonitorFromWindow};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{SPI_GETWORKAREA, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW};

/// Scale a design-time (96 DPI) length into physical pixels.
pub fn scaled(value: i32, dpi: i32) -> i32 {
    (value * dpi.max(96) + 48) / 96
}

/// Effective UI DPI for a window's monitor (system DPI, with resolution floor + high-res shrink).
pub fn effective_for_window(window: HWND) -> i32 {
    unsafe {
        if window.is_invalid() {
            return effective_at_point(POINT { x: 0, y: 0 });
        }
        let system = GetDpiForWindow(window).max(96) as i32;
        let monitor = MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST);
        let (fallback, width, height) = metrics_for_monitor(monitor);
        finalize_effective(system.max(fallback), width, height)
    }
}

/// Effective UI DPI for the monitor under a screen point.
pub fn effective_at_point(point: POINT) -> i32 {
    unsafe {
        let monitor = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
        let system = system_dpi_via_probe(point).unwrap_or(96);
        let (fallback, width, height) = metrics_for_monitor(monitor);
        finalize_effective(system.max(fallback), width, height)
    }
}

/// Apply the 25% shrink on panels taller/wider than ~1080 on the short side.
pub fn finalize_effective(dpi: i32, width: i32, height: i32) -> i32 {
    let dpi = dpi.max(96);
    let short = width.min(height).max(1);
    if short > 1080 { (dpi * 3 / 4).max(96) } else { dpi }
}

/// Resolution-only floor from a monitor (or work-area) pixel size.
///
/// Uses the shorter side so landscape 1080p/1440p/2160p and portrait panels classify the
/// same way. Thresholds sit between common panel heights. On short-side > 1080 these
/// floors are later reduced by [`finalize_effective`].
pub fn resolution_fallback_dpi(width: i32, height: i32) -> i32 {
    let short = width.min(height).max(1);
    if short >= 2000 {
        144 // ~4K → 150% (before high-res shrink → 108)
    } else if short >= 1300 {
        120 // ~1440p / 2K → 125% (before high-res shrink → 96)
    } else {
        96 // ~1080p → 100%
    }
}

unsafe fn metrics_for_monitor(monitor: windows::Win32::Graphics::Gdi::HMONITOR) -> (i32, i32, i32) {
    unsafe {
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        if GetMonitorInfoW(monitor, &mut info).as_bool() {
            let r = info.rcMonitor;
            let width = r.right - r.left;
            let height = r.bottom - r.top;
            return (resolution_fallback_dpi(width, height), width, height);
        }
        let mut area = RECT::default();
        let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some((&mut area as *mut RECT).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
        let width = area.right - area.left;
        let height = area.bottom - area.top;
        (resolution_fallback_dpi(width, height), width, height)
    }
}

/// `GetDpiForWindow` needs a real HWND on the target monitor; probe when we only have a point.
unsafe fn system_dpi_via_probe(point: POINT) -> Option<i32> {
    use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP};
    use windows::core::w;
    unsafe {
        let probe = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            w!("STATIC"),
            None,
            WS_POPUP,
            point.x,
            point.y,
            8,
            8,
            None,
            None,
            None,
            None,
        )
        .ok()?;
        let dpi = GetDpiForWindow(probe).max(96) as i32;
        let _ = DestroyWindow(probe);
        Some(dpi)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolution_fallback_matches_common_panels() {
        assert_eq!(resolution_fallback_dpi(1920, 1080), 96);
        assert_eq!(resolution_fallback_dpi(2560, 1440), 120);
        assert_eq!(resolution_fallback_dpi(3840, 2160), 144);
        // Portrait / ultrawide: classify by the short side.
        assert_eq!(resolution_fallback_dpi(1080, 1920), 96);
        assert_eq!(resolution_fallback_dpi(3440, 1440), 120);
    }

    #[test]
    fn high_res_shrink_leaves_1080_alone() {
        assert_eq!(finalize_effective(96, 1920, 1080), 96);
        assert_eq!(finalize_effective(120, 1920, 1080), 120);
        assert_eq!(finalize_effective(96, 1080, 1920), 96);
    }

    #[test]
    fn high_res_shrink_reduces_2k_and_4k() {
        // 2K floor 120 → 90 → clamp 96 (100%)
        assert_eq!(finalize_effective(120, 2560, 1440), 96);
        // 4K floor 144 → 108 (~112.5%)
        assert_eq!(finalize_effective(144, 3840, 2160), 108);
        // System 150% on 2K → 108
        assert_eq!(finalize_effective(144, 2560, 1440), 108);
        // System 200% on 4K → 144 (150%)
        assert_eq!(finalize_effective(192, 3840, 2160), 144);
    }

    #[test]
    fn scaled_rounds_half_up_at_125_percent() {
        assert_eq!(scaled(16, 96), 16);
        assert_eq!(scaled(16, 120), 20);
        assert_eq!(scaled(16, 144), 24);
    }
}
