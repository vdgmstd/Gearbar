//! Windows' own mouse settings, the ones in Settings → Bluetooth & devices → Mouse: the pointer
//! speed (1-20, 10 by default) and "Enhance pointer precision" (the pointer acceleration).
//! They apply to every mouse at once; Windows keeps no speed per device.

use core::ffi::c_void;
use windows::Win32::UI::WindowsAndMessaging::{
    SPI_GETMOUSE, SPI_GETMOUSESPEED, SPI_SETMOUSE, SPI_SETMOUSESPEED, SPIF_SENDCHANGE, SPIF_UPDATEINIFILE,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
};

pub const SPEED_MIN: i32 = 1;
pub const SPEED_MAX: i32 = 20;

/// Windows' acceleration thresholds and level with "Enhance pointer precision" on (its defaults).
const PRECISION_ON: [i32; 3] = [6, 10, 1];
const PRECISION_OFF: [i32; 3] = [0, 0, 0];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PointerState {
    pub speed: i32,
    pub precision: bool,
}

impl Default for PointerState {
    fn default() -> Self {
        Self { speed: 10, precision: true }
    }
}

/// The current settings (Windows' defaults when they cannot be read).
pub fn read() -> PointerState {
    let mut state = PointerState::default();
    unsafe {
        let mut speed: i32 = 0;
        if SystemParametersInfoW(
            SPI_GETMOUSESPEED,
            0,
            Some((&mut speed as *mut i32).cast::<c_void>()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_ok()
        {
            state.speed = speed.clamp(SPEED_MIN, SPEED_MAX);
        }
        let mut mouse = [0i32; 3];
        if SystemParametersInfoW(SPI_GETMOUSE, 0, Some(mouse.as_mut_ptr().cast::<c_void>()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)).is_ok()
        {
            state.precision = mouse[2] != 0;
        }
    }
    state
}

/// Flags for a change: while a slider is dragged only the live value, on release also saved and
/// announced to other programs.
fn flags(save: bool) -> SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS {
    if save { SPIF_UPDATEINIFILE | SPIF_SENDCHANGE } else { SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0) }
}

/// Sets the pointer speed (clamped to 1-20).
pub fn set_speed(speed: i32, save: bool) -> bool {
    let speed = speed.clamp(SPEED_MIN, SPEED_MAX) as usize;
    unsafe { SystemParametersInfoW(SPI_SETMOUSESPEED, 0, Some(speed as *mut c_void), flags(save)).is_ok() }
}

/// Turns "Enhance pointer precision" on or off.
pub fn set_precision(on: bool) -> bool {
    let mut mouse = if on { PRECISION_ON } else { PRECISION_OFF };
    unsafe { SystemParametersInfoW(SPI_SETMOUSE, 0, Some(mouse.as_mut_ptr().cast::<c_void>()), flags(true)).is_ok() }
}

/// The speed at `x` on a slider track from `left` to `right`.
pub fn speed_at(x: i32, left: i32, right: i32) -> i32 {
    if right <= left {
        return SPEED_MIN;
    }
    let t = (x - left) as f32 / (right - left) as f32;
    SPEED_MIN + (t.clamp(0.0, 1.0) * (SPEED_MAX - SPEED_MIN) as f32).round() as i32
}

/// Where `speed` sits on a slider track from `left` to `right`.
pub fn speed_x(speed: i32, left: i32, right: i32) -> i32 {
    let t = (speed.clamp(SPEED_MIN, SPEED_MAX) - SPEED_MIN) as f32 / (SPEED_MAX - SPEED_MIN) as f32;
    left + ((right - left) as f32 * t).round() as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slider_maps_both_ways() {
        assert_eq!(speed_at(0, 0, 190), 1);
        assert_eq!(speed_at(190, 0, 190), 20);
        assert_eq!(speed_at(-50, 0, 190), 1);
        assert_eq!(speed_at(500, 0, 190), 20);
        for speed in SPEED_MIN..=SPEED_MAX {
            assert_eq!(speed_at(speed_x(speed, 10, 200), 10, 200), speed);
        }
    }

    /// Reads this PC's settings without changing them.
    #[test]
    fn reads_the_current_settings() {
        let state = read();
        assert!((SPEED_MIN..=SPEED_MAX).contains(&state.speed));
    }
}
