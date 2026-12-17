//! Wake-up of a sleeping wireless mouse, by event instead of polling: while a mouse is asleep
//! behind its plugged-in receiver, the controller window subscribes to raw mouse input
//! (RIDEV_INPUTSINK, mice only — never keyboards) and the first movement that comes through that
//! receiver means the mouse is awake, so a full read can show it right away. The subscription ends
//! as soon as no mouse is asleep or the wake-up was seen.
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use windows::Win32::Foundation::{HANDLE, HWND, LPARAM};
use windows::Win32::UI::Input::{
    GetRawInputData, GetRawInputDeviceInfoW, HRAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER, RID_HEADER, RIDEV_INPUTSINK, RIDEV_REMOVE,
    RIDI_DEVICENAME, RegisterRawInputDevices,
};

thread_local! {
    /// Receivers (VID, PID) of the mice that are asleep right now.
    static WATCHED: RefCell<Vec<(u16, u16)>> = const { RefCell::new(Vec::new()) };
    static REGISTERED: Cell<bool> = const { Cell::new(false) };
    /// Raw input device handle → (VID, PID) from its interface path (None: not a USB HID path).
    static DEVICES: RefCell<HashMap<isize, Option<(u16, u16)>>> = RefCell::new(HashMap::new());
}

fn register(window: HWND, on: bool) -> bool {
    let device = RAWINPUTDEVICE {
        usUsagePage: 0x01, // generic desktop
        usUsage: 0x02,     // mouse
        dwFlags: if on { RIDEV_INPUTSINK } else { RIDEV_REMOVE },
        hwndTarget: if on { window } else { HWND(std::ptr::null_mut()) },
    };
    unsafe { RegisterRawInputDevices(&[device], size_of::<RAWINPUTDEVICE>() as u32).is_ok() }
}

/// Watch the receivers of the mice asleep now (empty: stop watching).
pub fn sync(window: HWND, receivers: &[(u16, u16)]) {
    WATCHED.with(|watched| *watched.borrow_mut() = receivers.to_vec());
    let want = !receivers.is_empty();
    if want != REGISTERED.get() && register(window, want) {
        REGISTERED.set(want);
    }
}

/// `VID_xxxx&PID_yyyy` from a HID interface path.
fn vid_pid(path: &str) -> Option<(u16, u16)> {
    let upper = path.to_ascii_uppercase();
    let hex = |tag: &str| {
        let start = upper.find(tag)? + tag.len();
        u16::from_str_radix(upper.get(start..start + 4)?, 16).ok()
    };
    Some((hex("VID_")?, hex("PID_")?))
}

fn device_id(device: HANDLE) -> Option<(u16, u16)> {
    let key = device.0 as isize;
    if let Some(known) = DEVICES.with(|devices| devices.borrow().get(&key).copied()) {
        return known;
    }
    let mut buffer = [0u16; 512];
    let mut length = buffer.len() as u32;
    let written = unsafe { GetRawInputDeviceInfoW(Some(device), RIDI_DEVICENAME, Some(buffer.as_mut_ptr().cast()), &mut length) };
    let id = if written == u32::MAX || written == 0 {
        None
    } else {
        vid_pid(&String::from_utf16_lossy(&buffer[..(written as usize).min(buffer.len())]))
    };
    DEVICES.with(|devices| devices.borrow_mut().insert(key, id));
    id
}

/// WM_INPUT: true when the input came through a watched receiver (the mouse woke up). Watching
/// stops then; the caller reads the devices.
pub fn on_input(window: HWND, lparam: LPARAM) -> bool {
    if !REGISTERED.get() {
        return false;
    }
    let mut header = RAWINPUTHEADER::default();
    let mut size = size_of::<RAWINPUTHEADER>() as u32;
    let read = unsafe {
        GetRawInputData(
            HRAWINPUT(lparam.0 as *mut _),
            RID_HEADER,
            Some((&mut header as *mut RAWINPUTHEADER).cast()),
            &mut size,
            size_of::<RAWINPUTHEADER>() as u32,
        )
    };
    if read == u32::MAX {
        return false;
    }
    let Some(id) = device_id(header.hDevice) else { return false };
    if !WATCHED.with(|watched| watched.borrow().contains(&id)) {
        return false;
    }
    sync(window, &[]);
    true
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_vid_pid_from_interface_path() {
        let path = r"\\?\HID#VID_1532&PID_00AB&MI_00#7&2b1a3c4d&0&0000#{378de44c-56ef-11d1-bc8c-00a0c91405dd}";
        assert_eq!(super::vid_pid(path), Some((0x1532, 0x00AB)));
        assert_eq!(super::vid_pid(r"\\?\ACPI#PNP0F13#4&1"), None);
    }
}
