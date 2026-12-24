use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::time::{Duration, Instant};

use gearbar::device::{DeviceKind, DeviceStatus};
use gearbar::{
    hid::{self, HidDev},
    util::wide,
};
use windows::Win32::Foundation::{GlobalFree, HANDLE, HWND};
use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};

/// The key of the PC's own battery: the same on every PC.
pub const PC_BATTERY: &str = "system:battery";

pub fn pc_battery() -> Option<DeviceStatus> {
    let mut power = SYSTEM_POWER_STATUS::default();
    unsafe {
        GetSystemPowerStatus(&mut power).ok()?;
    }
    if power.BatteryFlag & 128 != 0 || power.BatteryLifePercent > 100 {
        return None;
    }
    Some(DeviceStatus {
        key: PC_BATTERY.into(),
        name: "PC battery".into(),
        kind: DeviceKind::Other,
        percent: i32::from(power.BatteryLifePercent),
        charging: power.BatteryFlag & 8 != 0,
        via: "Windows".into(),
        ..Default::default()
    })
}

pub fn device_report(readings: Vec<DeviceStatus>) -> String {
    let mut report = format!("GearBar {}\r\n\r\nDetected:\r\n", env!("CARGO_PKG_VERSION"));
    for reading in readings.iter().filter(|reading| reading.connected && !reading.asleep) {
        let _ = writeln!(report, "{} | {} | {}", reading.name, reading.status_text(), reading.via);
    }
    report.push_str("\r\nHID (VID:PID page:usage sizes product):\r\n");
    let collections = hid::enum_hid();
    let known: BTreeSet<_> = readings.iter().filter_map(|device| device.hw).collect();
    let mut candidates = Vec::new();
    for collection in collections {
        let lower = collection.path.to_ascii_lowercase();
        if lower.contains("bthenum") || lower.contains("bthle") || lower.contains("{00001812-") || lower.contains("{00001124-") {
            continue;
        }
        let name: String = hid::product_string(&collection).chars().filter(|c| !c.is_control()).collect();
        let header = format!("{:04X}:{:04X} {:04X}:{:04X}", collection.vid, collection.pid, collection.page(), collection.usage());
        let _ =
            writeln!(report, "{header} in={} out={} feature={} {name}", collection.in_len(), collection.out_len(), collection.feat_len());
        if collection.page() >= 0xff00
            && collection.in_len() >= 8
            && !known.contains(&(collection.vid, collection.pid))
            && candidates.len() < 12
        {
            candidates.push((header, collection));
        }
    }
    report.push_str("\r\nListen-only capture (10 s, nothing sent to devices):\r\n");
    if candidates.is_empty() {
        report.push_str("(no unsupported vendor channels)\r\n");
    }
    let entries = std::thread::scope(|scope| {
        let captures: Vec<_> = candidates
            .into_iter()
            .map(|(header, collection)| {
                scope.spawn(move || {
                    let mut frames = BTreeSet::new();
                    if let Some(device) = HidDev::open_read_only(&collection) {
                        let end = Instant::now() + Duration::from_secs(10);
                        while frames.len() < 6 && Instant::now() < end {
                            let Some(frame) = device.read(100) else {
                                std::thread::sleep(Duration::from_millis(10));
                                continue;
                            };
                            frames.insert(frame.into_iter().take(64).collect::<Vec<_>>());
                        }
                    }
                    (header, frames)
                })
            })
            .collect();
        captures.into_iter().filter_map(|capture| capture.join().ok()).collect::<Vec<_>>()
    });
    for (label, frames) in entries {
        let _ = writeln!(report, "{label}: {} distinct reports", frames.len());
        for frame in frames {
            let _ = writeln!(report, "  {}", frame.iter().map(|byte| format!("{byte:02X}")).collect::<Vec<_>>().join(" "));
        }
    }
    report
}

pub fn copy_to_clipboard(owner: HWND, text: &str) -> bool {
    let data = wide(text);
    unsafe {
        let Ok(memory) = GlobalAlloc(GMEM_MOVEABLE, data.len() * 2) else { return false };
        let buffer = GlobalLock(memory);
        if buffer.is_null() {
            let _ = GlobalFree(Some(memory));
            return false;
        }
        std::ptr::copy_nonoverlapping(data.as_ptr(), buffer.cast::<u16>(), data.len());
        let _ = GlobalUnlock(memory);
        if OpenClipboard(Some(owner)).is_err() {
            let _ = GlobalFree(Some(memory));
            return false;
        }
        let copied = EmptyClipboard().is_ok() && SetClipboardData(u32::from(CF_UNICODETEXT.0), Some(HANDLE(memory.0))).is_ok();
        let _ = CloseClipboard();
        if !copied {
            let _ = GlobalFree(Some(memory));
        }
        copied
    }
}
