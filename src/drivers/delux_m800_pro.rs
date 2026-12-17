//! Delux M800 Pro on the 248A:5B2F 2.4 GHz receiver.
//!
//! The 33-byte feature report 0x0C is documented in the Compx HID driver
//! proposal (hid-compx.c, tested on an Ajazz AJ179P). Only the read-only status command is sent.
use std::sync::atomic::{AtomicU8, Ordering};
use std::thread;
use std::time::Duration;

use crate::device::{DeviceKind, DeviceStatus, PollContext};
use crate::hid::HidDev;

const VID: u16 = 0x248A;
const PID: u16 = 0x5B2F;
const LEN: u16 = 33;
static SEQUENCE: AtomicU8 = AtomicU8::new(1);

fn request() -> [u8; LEN as usize] {
    let mut r = [0; LEN as usize];
    r[0] = 0x0C;
    r[1] = 0x01;
    r[2] = 0x20;
    r[4] = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    r
}

/// A zero level or empty payload means the receiver has no current mouse reading.
fn parse(r: &[u8]) -> Option<(i32, bool, bool)> {
    if r.len() < 20 || r[0] != 0x0C || r[2] != 0x20 || r[6] == 0 {
        return None;
    }
    let level = r[18];
    if !(1..=100).contains(&level) || r[19] > 2 {
        return None;
    }
    Some((level as i32, r[19] == 1, r[19] == 2))
}

pub fn poll(ctx: &mut PollContext) {
    if ctx.is_claimed(VID, PID) {
        return;
    }
    let colls = ctx.find(VID, PID, |c| c.page() == 0xFF00 && c.usage() == 1 && c.feat_len() == LEN);
    let Some(c) = colls.first() else { return };
    let Some(d) = HidDev::open_feature_only(c) else { return };
    let reading = (0..2).find_map(|_| {
        if d.set_feature_exact(&request()) {
            thread::sleep(Duration::from_millis(30));
            d.get_feature_exact(0x0C, LEN as usize).and_then(|r| parse(&r))
        } else {
            None
        }
    });
    let base = DeviceStatus {
        key: "delux:m800-pro".into(),
        name: "Delux M800 Pro".into(),
        kind: DeviceKind::Mouse,
        via: "2.4 GHz receiver".into(),
        hw: Some((VID, PID)),
        grace_sec: 1800,
        ..Default::default()
    };
    match reading {
        Some((percent, charging, full)) => ctx.add(DeviceStatus { percent, charging, full, ..base }, VID, PID),
        None => ctx.add(DeviceStatus { connected: false, ..base }, VID, PID),
    }
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn status_reply() {
        let mut r = [0; 33];
        r[0] = 0x0C;
        r[2] = 0x20;
        r[6] = 1;
        r[18] = 67;
        assert_eq!(parse(&r), Some((67, false, false)));
        r[19] = 1;
        assert_eq!(parse(&r), Some((67, true, false)));
        r[19] = 2;
        assert_eq!(parse(&r), Some((67, false, true)));
        r[18] = 0;
        assert_eq!(parse(&r), None);
    }
}
