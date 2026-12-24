//! Razer wireless mice, keyboards and dongles (VID 1532), 90-byte feature report protocol:
//!   [0] status  [1] transaction id  [2..3] remaining packets  [4] protocol type  [5] data size
//!   [6] command class  [7] command id  [8..87] arguments  [88] crc (xor of 2..87)  [89] reserved
//! Battery: class 07 id 80 -> args[1] = 0..255. Charging: class 07 id 84 -> args[1] = 1.
//! Reference: OpenRazer.
use crate::device::{DeviceKind, DeviceStatus, PollContext};
use crate::hid::{self, HidColl, HidDev};
use crate::util::{clamp100, guess_kind, hex4, sleep_ms};

fn keyboard_battery_tid(pid: u16) -> u8 {
    match pid {
        0x025C | 0x0271 | 0x0290 | 0x0296 | 0x02BA | 0x02C9 | 0x02D2 | 0x02D5 => 0x9F,
        0x0258 | 0x0292 | 0x0298 | 0x02B9 | 0x02CD | 0x02D4 | 0x02D7 => 0x1F,
        0x025A => 0x3F,
        _ => 0,
    }
}

#[derive(PartialEq, Clone, Copy)]
enum Rz {
    Ok,
    Offline,
    Unsupported,
    NoReply,
}

/// One request at a time: a device has a single mailbox for the replies, and the battery reads and
/// the lighting (`crate::lighting`) run on different threads.
static MAILBOX: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn crc(report: &[u8]) -> u8 {
    report[2..88].iter().fold(0, |a, b| a ^ b)
}

/// Report id 0, then the 90-byte report.
fn packet(tid: u8, cls: u8, id: u8, size: u8, args: &[u8]) -> Vec<u8> {
    let mut rep = vec![0u8; 91];
    let r = &mut rep[1..];
    r[1] = tid;
    r[5] = size;
    r[6] = cls;
    r[7] = id;
    r[8..8 + args.len()].copy_from_slice(args);
    r[88] = crc(r);
    rep
}

/// How a device answered a lighting command.
#[derive(PartialEq, Clone, Copy, Debug)]
pub(crate) enum Answer {
    Ok,
    /// Behind its receiver, but asleep or out of range.
    Asleep,
    No,
}

/// Sends lighting commands (id, size, arguments) of class 0F one after another without waiting for
/// answers, `pause` ms apart: a picture for lights that take single colours.
pub(crate) fn lighting_stream(d: &HidDev, tid: u8, commands: &[(u8, Vec<u8>)], pause: u64) -> bool {
    let _one = MAILBOX.lock().unwrap_or_else(|e| e.into_inner());
    commands.iter().all(|(id, args)| {
        let sent = d.set_feature_strict(&packet(tid, 0x0F, *id, args.len() as u8, args));
        sleep_ms(pause);
        sent
    })
}

/// Lighting commands (class 0F, on older devices 03). The reply names its own data size, which can
/// be smaller than the one asked for. A command is sent at most twice: a write must not pile up.
pub(crate) fn lighting(d: &HidDev, tid: u8, cls: u8, id: u8, size: u8, args: &[u8]) -> (Answer, Vec<u8>) {
    let _one = MAILBOX.lock().unwrap_or_else(|e| e.into_inner());
    let report = packet(tid, cls, id, size, args);
    for _ in 0..2 {
        if !d.set_feature_strict(&report) {
            return (Answer::No, vec![]);
        }
        for wait in [8, 8, 16, 32, 32, 64] {
            sleep_ms(wait);
            let Some(reply) = d.get_feature(0).filter(|r| r.len() >= 91) else { continue };
            let a = &reply[1..];
            if a[1] != tid || a[6] != cls || a[7] != id || a[88] != crc(a) {
                continue; // another program's reply
            }
            match a[0] {
                0x02 => return (Answer::Ok, a[8..88].to_vec()),
                0x04 => return (Answer::Asleep, vec![]),
                0x03 | 0x05 => return (Answer::No, vec![]),
                _ => {} // new or busy
            }
        }
    }
    (Answer::No, vec![])
}

fn command(d: &HidDev, tid: u8, cls: u8, id: u8, size: u8) -> (Rz, Vec<u8>) {
    let _one = MAILBOX.lock().unwrap_or_else(|e| e.into_inner());
    let rep = packet(tid, cls, id, size, &[]);
    let kb = keyboard_battery_tid(d.coll().pid) != 0;
    let mut send = true;
    for attempt in 0..8 {
        if send && !d.set_feature(&rep) {
            return (Rz::NoReply, vec![]);
        }
        sleep_ms(if kb {
            5
        } else if attempt == 0 {
            15
        } else {
            40
        });
        send = true;
        let Some(resp) = d.get_feature(0).filter(|r| r.len() >= 91) else { continue };
        let a = &resp[1..];
        if a[1] != tid || a[2] != 0 || a[3] != 0 || a[4] != 0 || a[5] != size || a[6] != cls || a[7] != id || a[88] != crc(a) {
            continue; // Synapse shares the mailbox
        }
        match a[0] {
            0x01 => send = false, // busy
            0x02 => return (Rz::Ok, a[8..88].to_vec()),
            // Our own reply saying the device is not there (asleep / out of range, or a transaction
            // id this receiver does not use). Asking again only keeps the receiver busy.
            0x04 => return (Rz::Offline, vec![]),
            0x03 | 0x05 => return (Rz::Unsupported, vec![]),
            _ => {}
        }
    }
    (Rz::NoReply, vec![])
}

pub(crate) fn clean_name(mut n: String) -> String {
    for suf in [" Dongle", " (Wired)", " (Wireless)", " Wireless Receiver", " Receiver", " HyperSpeed Dongle"] {
        if n.len() > suf.len() && n.ends_with(suf) {
            n.truncate(n.len() - suf.len());
        }
    }
    if n.is_empty() { "Razer device".into() } else { n }
}

pub(crate) fn kind(colls: &[HidColl], vid: u16, pid: u16, name: &str) -> DeviceKind {
    let n = name.to_lowercase();
    if n.contains("keyboard") || n.contains("blackwidow") || n.contains("huntsman") || n.contains("ornata") || n.contains("deathstalker") {
        return DeviceKind::Keyboard;
    }
    let k = hid::kind_from_collections(colls, vid, pid);
    if k != DeviceKind::Other { k } else { guess_kind(name) }
}

/// Transaction id that answered for each product, tried alone on later reads: a sleeping mouse
/// then costs one request instead of one per candidate id.
static WORKING_TID: std::sync::Mutex<Vec<(u16, u8)>> = std::sync::Mutex::new(Vec::new());

fn known_tid(pid: u16) -> Option<u8> {
    WORKING_TID.lock().ok()?.iter().find(|(p, _)| *p == pid).map(|(_, tid)| *tid)
}

fn remember_tid(pid: u16, tid: u8) {
    if let Ok(mut known) = WORKING_TID.lock() {
        known.retain(|(p, _)| *p != pid);
        known.push((pid, tid));
    }
}

pub fn poll(ctx: &mut PollContext) {
    let first = ctx.out.len();
    for (vid, pid) in ctx.products(0x1532) {
        for c in ctx.find(vid, pid, |c| c.feat_len() == 91) {
            let Some(d) = HidDev::open_feature_only(&c) else { continue };
            let kb_tid = keyboard_battery_tid(pid);
            let tids: Vec<u8> = if kb_tid != 0 {
                vec![kb_tid]
            } else if let Some(tid) = known_tid(pid) {
                vec![tid]
            } else {
                vec![0x1F, 0x3F, 0xFF, 0x08, 0x9F]
            };
            let (mut res, mut tid, mut args, mut saw_offline) = (Rz::NoReply, 0u8, vec![], false);
            for t in tids {
                let (r, a) = command(&d, t, 0x07, 0x80, 0x02);
                if r == Rz::Ok {
                    (res, tid, args) = (r, t, a);
                    remember_tid(pid, t);
                    break;
                }
                saw_offline |= r == Rz::Offline;
            }
            if res != Rz::Ok && saw_offline {
                res = Rz::Offline;
            }
            if res != Rz::Ok && res != Rz::Offline {
                continue;
            }
            let name = clean_name(hid::product_string(&c));
            let mut s = DeviceStatus {
                key: format!("razer:{}", hex4(pid)),
                kind: kind(&ctx.colls, vid, pid, &name),
                name,
                via: "Razer receiver".into(),
                grace_sec: 120,
                ..Default::default()
            };
            if res == Rz::Offline {
                s.connected = false;
            } else {
                s.percent = clamp100((args[1] as i32 * 100 + 127) / 255);
                let (r, ch) = command(&d, tid, 0x07, 0x84, 0x02);
                if r == Rz::Ok {
                    s.charging = ch[1] == 1;
                }
            }
            // Cable + receiver can report the same device; keep a live reading over an offline one.
            if let Some(e) = ctx.out[first..].iter_mut().find(|o| o.name == s.name) {
                if !e.connected && s.connected {
                    e.connected = true;
                    e.percent = s.percent;
                }
                e.charging |= s.charging;
                ctx.claim(vid, pid);
            } else {
                ctx.add(DeviceStatus { hw: Some((vid, pid)), ..s }, vid, pid);
            }
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packets_match_known_ones() {
        let battery = packet(0x1F, 0x07, 0x80, 0x02, &[]);
        assert_eq!((battery.len(), &battery[..9], battery[89]), (91, &[0, 0, 0x1F, 0, 0, 0, 2, 7, 0x80][..], 0x85));
        for (tid, cls, id, size, args, crc) in [
            (0x1F, 0x0F, 0x80, 0x50, &[0x00][..], 0xDF),
            (0x1F, 0x0F, 0x84, 0x03, &[0x00, 0x05, 0x00], 0x8D),
            (0x1F, 0x0F, 0x02, 0x09, &[0x00, 0x05, 0x01, 0x00, 0x00, 0x01, 0xFF, 0x00, 0x00], 0xFE),
            (0x3F, 0x0F, 0x02, 0x09, &[0x00, 0x04, 0x01, 0x00, 0x00, 0x01, 0x12, 0x34, 0x56], 0x70),
            (0x1F, 0x0F, 0x04, 0x03, &[0x00, 0x05, 0xFF], 0xF2),
            (0x3F, 0x03, 0x0A, 0x04, &[0x06, 0xFF, 0x00, 0x00], 0xF4),
            (0xFF, 0x03, 0x83, 0x03, &[0x00, 0x05, 0x00], 0x86),
            (0xFF, 0x03, 0x03, 0x03, &[0x00, 0x05, 0x00], 0x06),
        ] {
            let p = packet(tid, cls, id, size, args);
            assert_eq!((p[2], p[6], p[7], p[8], &p[9..9 + args.len()], p[89]), (tid, size, cls, id, args, crc));
        }
    }
}
