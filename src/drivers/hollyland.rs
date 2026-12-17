//! Hollyland LARK A2 wireless microphones on their USB-C receiver (VID 3547, PID 0411).
//!
//! Protocol from LARK Flow Bridge (MIT, github.com/geekyshubham/lark-flow-bridge, docs/HOW_IT_WORKS.md
//! and LARKFlowBridge.swift, after Hollyland's own LARK A2 web control), checked on this receiver.
//! Vendor collection FF90:0001, 64-byte report 55 each way. Only the status read is sent:
//!
//!   request  55 AA DD 10 40 00 00 ...           command 10 (status) to the receiver (40)
//!   reply    55 BB DD 10 80 LH LL | payload      LH LL = payload length (16)
//!            payload[0], [1]  transmitter 1 / 2 linked (01)
//!            payload[2], [3]  their battery level, 0..100
//!            payload[15]      bit 0 / 1: muted, bit 2 / 3: charging
//!
//! Example: `01 00 5D 00 ...` is transmitter 1 at 93 %, transmitter 2 off. The receiver itself has no
//! battery: with no transmitter linked it is shown disconnected. The transmitters' mute is their own
//! button (no USB command); muting in Windows is done on the receiver's audio input, like any device.
use crate::device::{DeviceKind, DeviceStatus, PollContext};
use crate::hid::{HidColl, HidDev};

const VID: u16 = 0x3547;
const LARK_A2: u16 = 0x0411;
const REPORT: u8 = 0x55;
const STATUS: u8 = 0x10;

/// One transmitter: level, charging, muted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Mic {
    level: i32,
    charging: bool,
    muted: bool,
}

/// The two transmitters of a status reply (report id included or not); None when it is not one.
fn parse(reply: &[u8]) -> Option<[Option<Mic>; 2]> {
    let r = reply.strip_prefix(&[REPORT]).unwrap_or(reply);
    if r.len() < 6 || r[0] != 0xBB || r[1] != 0xDD || r[2] != STATUS || r[3] != 0x80 {
        return None;
    }
    let declared = usize::from(r[4]) << 8 | usize::from(r[5]);
    let p = r.get(6..6 + declared.max(16))?;
    let mic = |i: usize| {
        (p[i] == 1 && p[2 + i] <= 100).then(|| Mic {
            level: i32::from(p[2 + i]),
            charging: p[15] & (4 << i) != 0,
            muted: p[15] & (1 << i) != 0,
        })
    };
    Some([mic(0), mic(1)])
}

fn read(c: &HidColl) -> Option<[Option<Mic>; 2]> {
    let d = HidDev::open(c)?;
    let mut request = vec![0u8; usize::from(c.out_len()).max(64)];
    request[..5].copy_from_slice(&[REPORT, 0xAA, 0xDD, STATUS, 0x40]);
    d.flush();
    d.ask(&request, 600, parse)
}

/// The entry for the receiver: the lower level of the linked transmitters, each listed in the detail.
fn status(mics: [Option<Mic>; 2], base: DeviceStatus) -> DeviceStatus {
    let linked: Vec<(usize, Mic)> = mics.iter().enumerate().filter_map(|(i, m)| m.map(|m| (i + 1, m))).collect();
    let Some(lowest) = linked.iter().map(|(_, m)| *m).min_by_key(|m| m.level) else {
        return DeviceStatus { connected: false, ..base };
    };
    let detail = if linked.len() > 1 {
        linked.iter().map(|(n, m)| format!("{n}: {}%", m.level)).collect::<Vec<_>>().join(", ")
    } else {
        String::new()
    };
    DeviceStatus { percent: lowest.level, charging: lowest.charging, detail, ..base }
}

pub fn poll(ctx: &mut PollContext) {
    let colls = ctx.find(VID, LARK_A2, |c| c.page() == 0xFF90 && c.in_len() >= 64 && c.out_len() >= 64);
    let Some(mics) = colls.iter().find_map(read) else { return };
    let base = DeviceStatus {
        key: "hollyland:lark-a2".into(),
        name: "Hollyland LARK A2".into(),
        kind: DeviceKind::Microphone,
        via: "2.4 GHz receiver".into(),
        hw: Some((VID, LARK_A2)),
        grace_sec: 60,
        ..Default::default()
    };
    ctx.add(status(mics, base), VID, LARK_A2);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply(payload: [u8; 16]) -> Vec<u8> {
        let mut r = vec![0x55, 0xBB, 0xDD, 0x10, 0x80, 0x00, 0x10];
        r.extend(payload);
        r.resize(64, 0);
        r
    }

    #[test]
    fn status_reply_from_the_receiver() {
        // Captured on a LARK A2: transmitter 1 at 93 %, transmitter 2 off.
        let r = reply([0x01, 0x00, 0x5D, 0x00, 0, 0, 0x02, 0x05, 0, 0, 0, 0, 0, 0, 0x04, 0x00]);
        assert_eq!(parse(&r), Some([Some(Mic { level: 93, charging: false, muted: false }), None]));
        assert_eq!(parse(&r[1..]), parse(&r));
    }

    #[test]
    fn both_transmitters_with_their_flags() {
        let r = reply([1, 1, 40, 80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0b1001]);
        let mics = parse(&r).unwrap();
        assert_eq!(mics[0], Some(Mic { level: 40, charging: false, muted: true }));
        assert_eq!(mics[1], Some(Mic { level: 80, charging: true, muted: false }));
        let s = status(mics, DeviceStatus::default());
        assert_eq!((s.percent, s.detail.as_str()), (40, "1: 40%, 2: 80%"));
    }

    #[test]
    fn other_replies_and_bad_levels_are_ignored() {
        let mut firmware = reply([0; 16]);
        firmware[3] = 0x41;
        assert_eq!(parse(&firmware), None);
        assert_eq!(parse(&[0x55, 0xBB, 0xDD, 0x10, 0x80, 0x00]), None);
        // Linked but an invalid level: unknown, not 255 %.
        let r = reply([1, 0, 0xFF, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(parse(&r), Some([None, None]));
        assert!(!status([None, None], DeviceStatus::default()).connected);
    }
}
