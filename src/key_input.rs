//! Key presses for the light effect that shows them: while a keyboard shows it, the controller
//! window subscribes to raw keyboard input (RIDEV_INPUTSINK). Which key it was goes to
//! `lighting::keys`, which keeps only when; nothing is stored, logged or sent. The subscription
//! ends with the effect.
use std::cell::Cell;

use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::UI::Input::{
    GetRawInputData, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER, RID_INPUT, RIDEV_INPUTSINK, RIDEV_REMOVE, RIM_TYPEKEYBOARD,
    RegisterRawInputDevices,
};
use windows::Win32::UI::WindowsAndMessaging::{RI_KEY_BREAK, RI_KEY_E0, RI_KEY_E1};

use gearbar::lighting::{self, Effect, Light, keys};

thread_local! {
    static LISTENING: Cell<bool> = const { Cell::new(false) };
}

/// Listens while one of `lights` shows the presses.
pub fn sync(window: HWND, lights: &[Light]) {
    let want = lights.iter().any(|light| light.look.on && light.look.effect == Effect::Keys && light.kind != lighting::Kind::All);
    if want == LISTENING.get() {
        return;
    }
    let device = RAWINPUTDEVICE {
        usUsagePage: 0x01, // generic desktop
        usUsage: 0x06,     // keyboard
        dwFlags: if want { RIDEV_INPUTSINK } else { RIDEV_REMOVE },
        hwndTarget: if want { window } else { HWND(std::ptr::null_mut()) },
    };
    if unsafe { RegisterRawInputDevices(&[device], size_of::<RAWINPUTDEVICE>() as u32).is_ok() } {
        LISTENING.set(want);
        keys::forget();
    }
}

/// WM_INPUT: true when it was a key (nobody else needs it then).
pub fn on_input(lparam: LPARAM) -> bool {
    if !LISTENING.get() {
        return false;
    }
    let mut input = RAWINPUT::default();
    let mut size = size_of::<RAWINPUT>() as u32;
    let read = unsafe {
        GetRawInputData(
            HRAWINPUT(lparam.0 as *mut _),
            RID_INPUT,
            Some((&mut input as *mut RAWINPUT).cast()),
            &mut size,
            size_of::<RAWINPUTHEADER>() as u32,
        )
    };
    if read == u32::MAX || input.header.dwType != RIM_TYPEKEYBOARD.0 {
        return false;
    }
    let key = unsafe { input.data.keyboard };
    let flags = u32::from(key.Flags);
    // Pause comes as E1 1D and a num lock of its own (45, virtual key 255).
    let usage = if flags & RI_KEY_E1 != 0 {
        (key.MakeCode == 0x1D).then_some(keys::PAUSE)
    } else if key.VKey == 0xFF {
        None
    } else {
        keys::of_scan_code(key.MakeCode, flags & RI_KEY_E0 != 0)
    };
    if let Some(usage) = usage {
        keys::pressed(usage, flags & RI_KEY_BREAK == 0);
    }
    true
}
