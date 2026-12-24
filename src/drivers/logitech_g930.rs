//! Logitech G930 wireless headset over its dedicated USB receiver (046D:0A1F).
//!
//! Pre-HID++ feature-report protocol as documented by HeadsetControl (GPL-3.0,
//! github.com/Sapd/HeadsetControl, lib/devices/logitech_g930.hpp) and Roliga's
//! g930-battery-percentage: usage page FF00 / usage 1, 64-byte feature reports.
//!
//!   request  FF 09 00 FD F4 10 05 B1 BF A0 04 00 …
//!   reply    (same report id FF; raw level in byte 13)
//!   map      raw 44..=91 → 0..=100%
//!
//! G HUB does not support this model; Logitech Gaming Software does. Read-only.
use crate::device::{DeviceKind, DeviceStatus, PollContext};
use crate::hid::{HidColl, HidDev};
use crate::util::{map_to_100, sleep_ms};

const VID: u16 = 0x046D;
pub const PID: u16 = 0x0A1F;
const LEN: usize = 64;
const BATTERY_MIN: i32 = 44;
const BATTERY_MAX: i32 = 91;

pub fn request() -> [u8; LEN] {
    let mut r = [0u8; LEN];
    r[..11].copy_from_slice(&[0xFF, 0x09, 0x00, 0xFD, 0xF4, 0x10, 0x05, 0xB1, 0xBF, 0xA0, 0x04]);
    r
}

/// Maps the raw G930 battery byte to 0..=100. Values outside the observed range clamp.
pub fn percent(raw: u8) -> i32 {
    map_to_100(raw as i32, BATTERY_MIN, BATTERY_MAX)
}

fn query(c: &HidColl) -> Option<i32> {
    let d = HidDev::open_feature_only(c)?;
    if !d.set_feature_exact(&request()) {
        return None;
    }
    // HeadsetControl reads the feature report three times with 100 ms gaps. A raw 0 is no reading
    // (the request itself has 0 there): it would show as 0 % and raise a low-battery alert.
    let mut last = None;
    for i in 0..3 {
        if let Some(buf) = d.get_feature_exact(0xFF, LEN).filter(|b| b.len() >= 14 && b[13] != 0) {
            last = Some(percent(buf[13]));
        }
        if i < 2 {
            sleep_ms(100);
        }
    }
    last
}

pub fn poll(ctx: &mut PollContext) {
    if ctx.is_claimed(VID, PID) {
        return;
    }
    let colls = ctx.find(VID, PID, |c| c.page() == 0xFF00 && c.usage() == 0x0001 && c.feat_len() as usize >= LEN);
    if colls.is_empty() {
        return;
    }
    let Some(pct) = colls.iter().find_map(query) else { return };
    ctx.add(
        DeviceStatus {
            key: "logi-g930".into(),
            name: "Logitech G930".into(),
            kind: DeviceKind::Headset,
            via: "2.4 GHz dongle".into(),
            percent: pct,
            vid: VID,
            hw: Some((VID, PID)),
            grace_sec: 60,
            ..Default::default()
        },
        VID,
        PID,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_frame() {
        let r = request();
        assert_eq!(&r[..11], &[0xFF, 0x09, 0x00, 0xFD, 0xF4, 0x10, 0x05, 0xB1, 0xBF, 0xA0, 0x04]);
        assert!(r[11..].iter().all(|&b| b == 0));
    }

    #[test]
    fn levels() {
        assert_eq!(percent(91), 100);
        assert_eq!(percent(44), 0);
        assert_eq!(percent(67), 48); // mid of 44..91
        assert_eq!(percent(100), 100); // clamp above
        assert_eq!(percent(10), 0); // clamp below
    }
}
