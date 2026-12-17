//! Razer BlackShark V3 Pro on its PC receiver / cable (OpenRazer #2838 / #2794).
//!
//! - 2.4 GHz dongle: `1532:0577`
//! - USB cable: `1532:0576` (same FF14 control + RF-wake collections; charging while on the cable)
//!
//! The Kraken V4 family speaks the same FF14 frames (`21` = level %, `2A` = charging; read-only):
//! - Kraken V4: receiver `1532:056C` (checked on hardware next to Synapse, which showed the same
//!   15 %), cable `056B`. With Synapse running the headset answers one request at a time and only
//!   after ~2.7-3.4 s; its replies carry a checksum without the report id.
//! - Kraken V4 Pro: control hub `0568`, cable `0567` (interface 4; protocol notes from
//!   github.com/RGBLizard/razer-kraken-v4-pro-linux: replies in 5-45 ms, checksum with the report id).
//!
//! Headset commands go to target `80` through a receiver or hub and to `00` over the cable. A headset
//! that is off is answered for by its receiver with `FF`; the receiver's own `20` (target `00`) tells
//! at once whether the headset is linked (`00`: no; a Kraken V4 charging while off is not).

use crate::device::{DeviceKind, DeviceStatus, PollContext};
use crate::hid::HidDev;
use crate::util::sleep_ms;

const VID: u16 = 0x1532;
const DONGLE: u16 = 0x0577;
const CABLE: u16 = 0x0576;

/// (pid, headset target, cable, key, name)
const KRAKENS: [(u16, u8, bool, &str, &str); 4] = [
    (0x056B, 0x00, true, "razer:kraken-v4", "Razer Kraken V4"),
    (0x056C, 0x80, false, "razer:kraken-v4", "Razer Kraken V4"),
    (0x0567, 0x00, true, "razer:kraken-v4-pro", "Razer Kraken V4 Pro"),
    (0x0568, 0x80, false, "razer:kraken-v4-pro", "Razer Kraken V4 Pro"),
];

fn checksum(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0, |accumulator, byte| accumulator ^ byte)
}

fn frame(route: u8, command: u8) -> [u8; 64] {
    let mut bytes = [0; 64];
    bytes[0] = 2;
    bytes[2] = 0x60;
    bytes[6] = 4;
    bytes[9] = route;
    bytes[10] = command;
    bytes[62] = checksum(&bytes[..62]);
    bytes
}

fn parse(reply: &[u8], command: u8) -> Option<u8> {
    (reply.len() >= 63 && reply[0] == 2 && reply[10] == command && reply[12] == 1 && checksum(&reply[..62]) == reply[62]).then(|| reply[13])
}

fn ask(control: &HidDev, command: u8) -> Option<u8> {
    control.flush();
    control.ask(&frame(0x80, command), 700, |reply| parse(reply, command))
}

fn kraken_parse(reply: &[u8], target: u8, command: u8) -> Option<u8> {
    // [11] = 1 is an answer (2 = a level the headset pushes by itself, left to the next read).
    let sum = checksum(reply.get(1..62)?);
    (reply.len() >= 63
        && reply[0] == 2
        && reply[1] == 2
        && reply[9] == target
        && reply[10] == command
        && reply[11] == 1
        && reply[12] >= 1
        && (reply[62] == sum || reply[62] == sum ^ 2))
        .then(|| reply[13])
}

/// Long enough for the slow relay next to Synapse. A headset that is off is answered for at once
/// (`FF`); only a silent receiver costs the full wait, on the poll thread, which just sleeps.
const KRAKEN_REPLY_MS: u64 = 4500;

fn read_kraken(ctx: &PollContext, (pid, target, cable, key, name): (u16, u8, bool, &str, &str)) -> Option<DeviceStatus> {
    let control = ctx
        .colls
        .iter()
        .filter(|c| c.vid == VID && c.pid == pid && c.usage() == 1 && c.in_len() >= 64 && c.out_len() >= 64)
        .find(|c| c.page() == 0xFF14 || (c.page() >= 0xFF00 && c.iface == 4))
        .and_then(HidDev::open)?;
    let ask = |command| control.ask(&frame(target, command), KRAKEN_REPLY_MS, |reply| kraken_parse(reply, target, command));
    // Through a receiver or hub, first ask it whether the headset is linked at all (answered in a
    // few ms): a headset that is off, or charging switched off, is not waited for.
    if target == 0x80 && control.ask(&frame(0, 0x20), 500, |reply| kraken_parse(reply, 0, 0x20)) == Some(0) {
        return None;
    }
    let Some(percent @ 0..=100) = ask(0x21) else { return None };
    // The receiver goes quiet about charging on some firmware; the cable always charges.
    let charging = cable || ask(0x2A) == Some(1);
    Some(DeviceStatus {
        key: key.into(),
        name: name.into(),
        kind: DeviceKind::Headset,
        via: if cable { "USB cable" } else { "2.4 GHz receiver" }.into(),
        percent: i32::from(percent),
        charging,
        hw: Some((VID, pid)),
        grace_sec: 180,
        ..Default::default()
    })
}

fn poll_krakens(ctx: &mut PollContext) {
    for family in KRAKENS.chunks(2) {
        // Cable first: the receiver goes quiet while the headset charges over USB.
        for &kraken in family {
            let pid = kraken.0;
            if ctx.is_claimed(VID, pid) || !ctx.colls.iter().any(|c| c.vid == VID && c.pid == pid) {
                continue;
            }
            if let Some(status) = read_kraken(ctx, kraken) {
                ctx.add(status, VID, pid);
                for other in family {
                    ctx.claim(VID, other.0)
                }
                break;
            }
        }
    }
}

fn read_product(ctx: &mut PollContext, pid: u16) -> Option<DeviceStatus> {
    let channels = ctx.colls.iter().filter(|c| c.vid == VID && c.pid == pid);
    let control = channels.clone().find(|c| c.page() == 0xFF14 && c.usage() == 1 && c.in_len() >= 64 && c.out_len() >= 64);
    let wake = channels.clone().find(|c| c.page() == 0x000B && c.usage() == 5 && c.out_len() >= 2);
    let (Some(control), Some(wake)) = (control.and_then(HidDev::open), wake.and_then(HidDev::open)) else { return None };
    control.flush();
    if !control.write(&frame(0, 0x02)) {
        return None;
    }
    sleep_ms(50);
    if !control.write(&frame(0, 0x2A)) {
        return None;
    }
    sleep_ms(50);
    for _ in 0..3 {
        let _ = wake.write(&[0x05, 0]);
        sleep_ms(5);
    }
    let charging_bit = ask(&control, 0x2A) == Some(1);
    let Some(percent @ 0..=100) = ask(&control, 0x21) else { return None };
    // On the USB cable the headset is powered from the host; the charging report is not always sent.
    let charging = charging_bit || pid == CABLE;
    Some(DeviceStatus {
        key: "razer:blackshark-v3-pro".into(),
        name: "Razer BlackShark V3 Pro".into(),
        kind: DeviceKind::Headset,
        via: if pid == CABLE { "USB cable" } else { "2.4 GHz receiver" }.into(),
        percent: i32::from(percent),
        charging,
        hw: Some((VID, pid)),
        grace_sec: 180,
        ..Default::default()
    })
}

pub fn poll(ctx: &mut PollContext) {
    // Prefer the cable when both are present — the dongle goes quiet while charging over USB.
    let on_cable = ctx.colls.iter().any(|c| c.vid == VID && c.pid == CABLE);
    let order = if on_cable { [CABLE, DONGLE] } else { [DONGLE, CABLE] };
    for pid in order {
        if ctx.is_claimed(VID, pid) {
            continue;
        }
        if let Some(status) = read_product(ctx, pid) {
            ctx.add(status, VID, pid);
            if on_cable {
                ctx.claim(VID, DONGLE);
            }
            return;
        }
    }
    poll_krakens(ctx);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_the_pc_receiver_status_packet() {
        let mut reply = frame(0x80, 0x21);
        assert_eq!(parse(&reply, 0x21), None);
        reply[12] = 1;
        reply[13] = 84;
        reply[62] = checksum(&reply[..62]);
        assert_eq!(parse(&reply, 0x21), Some(84));
        assert_eq!(parse(&reply, 0x2A), None);
        reply[62] ^= 1;
        assert_eq!(parse(&reply, 0x21), None);
    }

    #[test]
    fn reads_the_kraken_v4_replies() {
        // Captured from a Kraken V4 Pro at 15 % (Synapse showed the same), then its charging reply.
        let level = hex("020260000000050080802101010F");
        let charging = hex("020260000000050080802A01010000");
        assert_eq!(level[62], 0x49, "the captured frame carried 49 there");
        assert_eq!(kraken_parse(&level, 0x80, 0x21), Some(15));
        assert_eq!(kraken_parse(&level, 0x80, 0x2A), None);
        assert_eq!(kraken_parse(&level, 0x00, 0x21), None);
        assert_eq!(kraken_parse(&charging, 0x80, 0x2A), Some(0));
        // The idle "status 05" frames the receiver streams are not replies.
        assert_eq!(kraken_parse(&hex("020560000000050F8080000101010000"), 0x80, 0x00), None);
        // A level the headset pushes by itself ([11] = 2) is not the answer.
        assert_eq!(kraken_parse(&hex("020260000000050080802102010F"), 0x80, 0x21), None);
        let mut broken = level.clone();
        broken[62] ^= 1;
        assert_eq!(kraken_parse(&broken, 0x80, 0x21), None);
        // The V4 Pro's documented checksum includes the report id.
        let mut pro = level.clone();
        pro[62] = checksum(&pro[..62]);
        assert_eq!(kraken_parse(&pro, 0x80, 0x21), Some(15));
        assert_eq!(frame(0, 0x21)[9], 0);
    }

    /// A 64-byte report from its leading bytes, zero-filled, with the checksum the headset uses.
    fn hex(head: &str) -> Vec<u8> {
        let mut bytes: Vec<u8> = (0..head.len()).step_by(2).map(|i| u8::from_str_radix(&head[i..i + 2], 16).unwrap()).collect();
        bytes.resize(64, 0);
        bytes[62] = checksum(&bytes[1..62]);
        bytes
    }
}
