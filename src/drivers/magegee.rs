//! MageGee Light87 and Yunzii B87-class keyboards on the shared I-CHIP 2.4 GHz receiver
//! `056D:C077` (product string often "Wireless Receiver").
//!
//! Protocol as documented by yunzii-applet (MIT, github.com/jordan-lee-code/yunzii-applet,
//! battery_reader.py / CLAUDE.md, confirmed on a Yunzii B87) and matched to HID
//! reports for MageGee Light87 (`056D:C077` dongle, `28E9:307E` "i-gaming keyboard" while on a
//! USB-C data cable). Implemented here from those facts. Vendor collection FF00:0001, 64-byte
//! interrupt in/out, report id `0x0A`:
//!
//!   request  0A 05 00 …          (64 bytes)
//!   reply    0A 05 … LL VV …     LL = battery % at byte 14, VV = voltage×10 at byte 15
//!
//! The dongle caches the level from the last keyboard reconnect. Charging is detected by the
//! wired USB device enumerating (`28E9:307E` MageGee / `28E9:30AD` Yunzii); charge-only cables
//! do not enumerate it. One tray identity covers dongle and cable.
use crate::device::{DeviceKind, DeviceStatus, PollContext};
use crate::hid::{HidColl, HidDev};
use crate::util::Deadline;

const DONGLE_VID: u16 = 0x056D;
const DONGLE_PID: u16 = 0xC077;
const WIRED_VID: u16 = 0x28E9;
/// MageGee Light87 and Yunzii B87 wired enumerations.
const WIRED_PIDS: [u16; 2] = [0x307E, 0x30AD];
const KEY: &str = "ichip:056d:c077";
const REPORT: u8 = 0x0A;
const CMD_BATTERY: u8 = 0x05;
const BATTERY_AT: usize = 14;
const LEN: usize = 64;

pub fn request() -> [u8; LEN] {
    let mut r = [0u8; LEN];
    r[0] = REPORT;
    r[1] = CMD_BATTERY;
    r
}

/// Battery percent from a vendor reply (report id included).
pub fn decode(r: &[u8]) -> Option<i32> {
    (r.len() > BATTERY_AT && r[0] == REPORT && r[1] == CMD_BATTERY && (1..=100).contains(&r[BATTERY_AT])).then_some(r[BATTERY_AT] as i32)
}

/// Prefer a specific product string; otherwise MageGee / Yunzii from the wired pid.
pub fn display_name(product: &str, wired_pid: Option<u16>) -> String {
    let p = product.trim();
    let generic = p.is_empty() || p.eq_ignore_ascii_case("Wireless Receiver") || p.to_ascii_lowercase().contains("receiver");
    if !generic {
        let mut name = p;
        for suffix in [" 2.4G", " Wireless"] {
            name = name.strip_suffix(suffix).unwrap_or(name);
        }
        return name.to_string();
    }
    match wired_pid {
        Some(0x30AD) => "Yunzii B87".into(),
        _ => "MageGee Light87".into(),
    }
}

fn is_vendor(c: &HidColl) -> bool {
    c.page() == 0xFF00 && c.usage() == 0x0001 && c.in_len() as usize >= LEN && c.out_len() as usize >= LEN
}

fn query(d: &HidDev) -> Option<i32> {
    d.flush();
    if !d.write(&request()) {
        return None;
    }
    let end = Deadline::in_ms(500);
    while !end.passed() {
        if let Some(r) = d.read(end.left_ms())
            && let Some(level) = decode(&r)
        {
            return Some(level);
        }
    }
    None
}

fn wired_pid(ctx: &PollContext) -> Option<u16> {
    WIRED_PIDS.iter().copied().find(|&pid| ctx.colls.iter().any(|c| c.vid == WIRED_VID && c.pid == pid))
}

fn claim_wired(ctx: &mut PollContext) {
    for pid in WIRED_PIDS {
        if ctx.colls.iter().any(|c| c.vid == WIRED_VID && c.pid == pid) {
            ctx.claim(WIRED_VID, pid);
        }
    }
}

pub fn poll(ctx: &mut PollContext) {
    if ctx.is_claimed(DONGLE_VID, DONGLE_PID) {
        claim_wired(ctx);
        return;
    }
    let colls = ctx.find(DONGLE_VID, DONGLE_PID, is_vendor);
    let wired = wired_pid(ctx);
    let Some(first) = colls.first() else {
        let Some(pid) = wired else { return };
        if ctx.out.iter().any(|o| o.key == KEY) {
            ctx.claim(WIRED_VID, pid);
            return;
        }
        // Dongle unplugged: cable-only still counts as one identity (charging, level unknown).
        ctx.add(
            DeviceStatus {
                key: KEY.into(),
                name: display_name("", Some(pid)),
                kind: DeviceKind::Keyboard,
                via: "USB cable".into(),
                charging: true,
                percent: -1,
                hw: Some((WIRED_VID, pid)),
                grace_sec: 1800,
                ..Default::default()
            },
            WIRED_VID,
            pid,
        );
        return;
    };
    let charging = wired.is_some();
    let level = colls.iter().find_map(|c| HidDev::open(c).and_then(|d| query(&d)));
    let product = crate::hid::product_string(first);
    let s = DeviceStatus {
        key: KEY.into(),
        name: display_name(&product, wired),
        kind: DeviceKind::Keyboard,
        via: if charging { "USB cable".into() } else { "2.4 GHz receiver".into() },
        percent: level.unwrap_or(-1),
        charging,
        connected: level.is_some() || charging,
        hw: Some((DONGLE_VID, DONGLE_PID)),
        grace_sec: 1800,
        ..Default::default()
    };
    if level.is_none() && !charging {
        ctx.add(DeviceStatus { connected: false, ..s }, DONGLE_VID, DONGLE_PID);
    } else {
        ctx.add(s, DONGLE_VID, DONGLE_PID);
    }
    claim_wired(ctx);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_and_decode() {
        assert_eq!(request()[..2], [0x0A, 0x05]);
        let mut r = request().to_vec();
        r[BATTERY_AT] = 80;
        r[BATTERY_AT + 1] = 42; // 4.2 V
        assert_eq!(decode(&r), Some(80));
        r[BATTERY_AT] = 0;
        assert_eq!(decode(&r), None);
        r[1] = 0x06;
        r[BATTERY_AT] = 50;
        assert_eq!(decode(&r), None);
    }

    #[test]
    fn names() {
        assert_eq!(display_name("I-CHIP YUNZII B87 2.4G", None), "I-CHIP YUNZII B87");
        assert_eq!(display_name("Wireless Receiver", Some(0x307E)), "MageGee Light87");
        assert_eq!(display_name("Wireless Receiver", Some(0x30AD)), "Yunzii B87");
        assert_eq!(display_name("", None), "MageGee Light87");
    }
}
