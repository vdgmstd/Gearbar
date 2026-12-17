//! Ports of the 8BitDo, HyperX base station, and AULA F75 Max readers from the C# release.
use crate::device::{DeviceKind, DeviceStatus, PollContext};
use crate::hid::{self, HidColl, HidDev};
use crate::util::fnv1a;

fn ultimate2_reply(reply: &[u8]) -> Option<(u8, bool)> {
    if reply.len() < 19 || reply[..6] != [2, 4, 4, 0, 0x21, 1] {
        return None;
    }
    let percent = reply[18] & 0x7f;
    (1..=100).contains(&percent).then_some((percent, reply[18] & 0x80 != 0 && percent < 100))
}

fn alpha2_reply(reply: &[u8]) -> Option<(u8, bool)> {
    (reply.len() >= 7 && reply[..2] == [0x51, 2] && reply[2] <= 100).then(|| (reply[2], reply[6] & 0x80 != 0))
}

fn aula_reply(reply: &[u8]) -> Option<(u8, bool)> {
    (reply.len() >= 5 && reply[..3] == [0, 0x20, 1] && (1..=100).contains(&reply[4])).then(|| (reply[4], false))
}

fn ultimate2c_reply(reply: &[u8]) -> Option<(u8, bool)> {
    if reply.len() < 15 || (reply[0] != 1 && reply[0] != 4) {
        return None;
    }
    let status = reply[14];
    let percent = status & 0x7F;
    (percent <= 100).then_some((percent, status & 0x80 != 0 && percent < 100))
}

fn read_ultimate2c(channel: &HidColl) -> Option<(i32, bool)> {
    let port = HidDev::open_read_only(channel)?;
    port.flush();
    let end = crate::util::Deadline::in_ms(600);
    while !end.passed() {
        if let Some((percent, charging)) = port.read(end.left_ms().min(100)).and_then(|r| ultimate2c_reply(&r)) {
            return Some((i32::from(percent), charging));
        }
    }
    None
}

fn read(channel: &HidColl, request: &[u8], milliseconds: u64, parse: fn(&[u8]) -> Option<(u8, bool)>) -> Option<(i32, bool)> {
    let port = HidDev::open(channel)?;
    port.flush();
    port.ask(request, milliseconds, parse).map(|(percent, charging)| (i32::from(percent), charging))
}

pub fn poll(ctx: &mut PollContext) {
    for channel in ctx.colls.clone() {
        let (vid, pid) = (channel.vid, channel.pid);
        if ctx.is_claimed(vid, pid) {
            continue;
        }
        let (mut status, sample) = match (vid, pid, channel.page(), channel.usage(), channel.in_len(), channel.out_len()) {
            (0x2DC8, 0x310B, 0xFF7A, 1, 64, 64)
                if hid::product_string(&channel).to_ascii_lowercase().starts_with("8bitdo ultimate 2 wireless") =>
            {
                (
                    DeviceStatus {
                        key: "8bitdo:ultimate-2".into(),
                        name: "8BitDo Ultimate 2 Wireless for PC".into(),
                        via: "2.4 GHz receiver".into(),
                        kind: DeviceKind::Gamepad,
                        ..Default::default()
                    },
                    read(&channel, &[0x81, 4, 0x21, 1, 0, 0, 6], 350, ultimate2_reply),
                )
            }
            (0x2DC8, pid, 1, 5, in_len, _) if matches!(pid, 0x310A | 0x301A | 0x301B) && in_len >= 15 => (
                DeviceStatus {
                    key: "8bitdo:ultimate-2c".into(),
                    name: "8BitDo Ultimate 2C Wireless".into(),
                    via: "2.4 GHz receiver".into(),
                    kind: DeviceKind::Gamepad,
                    ..Default::default()
                },
                read_ultimate2c(&channel),
            ),
            (0x03F0, 0x08BE, 0xFF13, 0xFF00, 64, 64) => (
                DeviceStatus {
                    key: "hyperx:cloud-alpha-2-wireless".into(),
                    name: "HyperX Cloud Alpha 2 Wireless".into(),
                    via: "USB base station".into(),
                    kind: DeviceKind::Headset,
                    ..Default::default()
                },
                read(&channel, &[0x50, 2], 1000, alpha2_reply),
            ),
            (0x05AC, 0x024F, 0xFF60, 0x0061, 33, 33) => {
                let mut request = [0; 33];
                request[1] = 0x20;
                request[2] = 1;
                request[32] = 0x21;
                (
                    DeviceStatus {
                        key: format!("aula:f75-max:{:08x}", fnv1a(&channel.path)),
                        name: "AULA F75 Max".into(),
                        via: "2.4 GHz receiver".into(),
                        kind: DeviceKind::Keyboard,
                        ..Default::default()
                    },
                    read(&channel, &request, 500, aula_reply),
                )
            }
            _ => continue,
        };
        if let Some((percent, charging)) = sample {
            status.percent = percent;
            status.charging = charging;
            status.hw = Some((vid, pid));
            ctx.add(status, vid, pid);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_the_csharp_receiver_replies() {
        let mut pad = [0; 19];
        pad[..6].copy_from_slice(&[2, 4, 4, 0, 0x21, 1]);
        pad[18] = 0x80 | 42;
        assert_eq!(ultimate2_reply(&pad), Some((42, true)));
        assert_eq!(ultimate2_reply(&pad[..18]), None);
        assert_eq!(alpha2_reply(&[0x51, 2, 27, 0, 0, 0, 0x80]), Some((27, true)));
        assert_eq!(alpha2_reply(&[0x51, 2, 101, 0, 0, 0, 0]), None);
        assert_eq!(aula_reply(&[0, 0x20, 1, 0, 89]), Some((89, false)));
        assert_eq!(aula_reply(&[0, 0x20, 2, 0, 89]), None);
        let mut pad = [0; 15];
        pad[0] = 1;
        pad[14] = 0x80 | 55;
        assert_eq!(ultimate2c_reply(&pad), Some((55, true)));
        assert_eq!(ultimate2c_reply(&pad[..14]), None);
    }
}
