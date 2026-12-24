//! Sony headphones and earbuds over Bluetooth (WF-1000XM3 / XM4 / XM5, LinkBuds, WF-C…, WF-SP800N,
//! WH-1000XM2 … XM6, WH-CH720N, ULT WEAR, WI-…): their own protocol on an RFCOMM service, the one
//! Sony's Headphones Connect app uses. Windows only learns their level over the hands-free link; this
//! reads it, for each bud and the case, also while the hands-free microphone is off.
//!
//! Protocol from Gadgetbridge (AGPL-3.0, codeberg.org/Freeyourgadget/Gadgetbridge,
//! service/devices/sony/headphones: Message.java, SonyHeadphonesProtocol.java,
//! protocol/impl/v1 and v2, devices/sony/headphones/coordinators); implemented here from those
//! facts.
//!
//!   service  956C7B26-D49A-4BA8-B03F-B17D393CB6E2 (newer models) or 96CC203E-5068-46AD-B32D-E316F5E069BA
//!   frame    3E <type> <seq> <length: 4 bytes, big endian> <payload> <checksum> 3C
//!            checksum = low byte of the sum of type … payload; a 3C, 3D or 3E between the ends is
//!            sent as 3D followed by the byte AND EF
//!   types    01 acknowledgement, 0C command. Every command is acknowledged with seq 1 - its seq;
//!            ours carry the seq of the last acknowledgement we got (0 at first)
//!   init     0C 00 00, reply 01 …: 4 bytes long on protocol 1, 8 bytes on protocol 2
//!   battery  request 10 <kind> (protocol 1) / 22 <kind> (2); reply 11 / 23, also sent unasked as 13 / 25
//!            kind 00 single battery; both buds 01 (1) / 09 (2), 01 on the WF-C… models; case 02 / 0A
//!            reply <type> <kind> <level> <charging 01> [<right level> <right charging>]; a bud at
//!            level 0 is not reported (out of the case, or not linked)
//!
//! A read is a short session: connect, init, the battery requests the model has, disconnect. It
//! runs on its own thread every few minutes while Windows shows the device connected, so GearBar
//! never holds the headphones' link itself. Only the init and battery requests are sent; nothing
//! is ever set.
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Devices::Bluetooth::{AF_BTH, BTHPROTO_RFCOMM, SOCKADDR_BTH};
use windows::Win32::Networking::WinSock::{
    SEND_RECV_FLAGS, SO_RCVTIMEO, SO_SNDTIMEO, SOCK_STREAM, SOCKADDR, SOCKET, SOL_SOCKET, WSADATA, WSAStartup, closesocket, connect, recv,
    send, setsockopt, socket,
};
use windows::core::GUID;

/// The service of protocol 2's models (and some of protocol 1's).
pub const SERVICE_V2: GUID = GUID::from_u128(0x956C7B26_D49A_4BA8_B03F_B17D393CB6E2);
/// The service of older models.
pub const SERVICE_V1: GUID = GUID::from_u128(0x96CC203E_5068_46AD_B32D_E316F5E069BA);

const HEADER: u8 = 0x3E;
const TRAILER: u8 = 0x3C;
const ESCAPE: u8 = 0x3D;
const ESCAPE_MASK: u8 = 0xEF;
const ACK: u8 = 0x01;
const COMMAND: u8 = 0x0C;
const INIT_REPLY: u8 = 0x01;

/// How often the level is read while the device is connected.
const READ_EVERY: Duration = Duration::from_secs(3 * 60);
/// A level older than this is not shown (reads keep failing).
const KEEP: Duration = Duration::from_secs(10 * 60);
/// After a failed read, the next one waits this long.
const RETRY: Duration = Duration::from_secs(60);
/// The first read after connecting is waited for this long, so the level shows at once.
const FIRST_WAIT: Duration = Duration::from_secs(4);
/// Each step of a session (an acknowledgement, a reply) is waited for at most this long.
const STEP: Duration = Duration::from_millis(1500);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Version {
    V1,
    V2,
}

/// A battery the device reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Battery {
    /// Headphones: one battery.
    Single,
    /// Earbuds: left and right.
    Buds,
    /// Earbuds of the WF-C… series: left and right, under another code on protocol 2.
    BudsC,
    Case,
}

fn kind_code(version: Version, battery: Battery) -> u8 {
    match (version, battery) {
        (_, Battery::Single) => 0x00,
        (Version::V1, Battery::Buds | Battery::BudsC) | (Version::V2, Battery::BudsC) => 0x01,
        (Version::V2, Battery::Buds) => 0x09,
        (Version::V1, Battery::Case) => 0x02,
        (Version::V2, Battery::Case) => 0x0A,
    }
}

fn battery_of(version: Version, code: u8) -> Option<Battery> {
    match (version, code) {
        (_, 0x00) => Some(Battery::Single),
        (_, 0x01) | (Version::V2, 0x09) => Some(Battery::Buds),
        (Version::V1, 0x02) | (Version::V2, 0x0A) => Some(Battery::Case),
        _ => None,
    }
}

/// The battery request for `battery`.
pub fn battery_request(version: Version, battery: Battery) -> [u8; 2] {
    [if version == Version::V1 { 0x10 } else { 0x22 }, kind_code(version, battery)]
}

/// The batteries to ask for, by model name (Gadgetbridge's coordinators), alternatives first-wins:
/// each inner list is tried in order until one answers.
pub fn plan(name: &str, earbuds: bool) -> Vec<Vec<Battery>> {
    let n = name.to_ascii_uppercase();
    let buds_c = ["WF-C510", "WF-C700N", "WF-C710N"].iter().any(|m| n.contains(m));
    if n.contains("WF-C500") {
        vec![vec![Battery::BudsC]]
    } else if buds_c {
        vec![vec![Battery::BudsC], vec![Battery::Case]]
    } else if n.contains("WH-") || n.contains("WI-") || n.contains("ULT WEAR") || n.starts_with("SONY ULT") {
        vec![vec![Battery::Single]]
    } else if n.contains("WF-") || n.contains("LINKBUDS") || earbuds {
        vec![vec![Battery::Buds, Battery::BudsC], vec![Battery::Case]]
    } else {
        vec![vec![Battery::Single]]
    }
}

/// What a device last reported: (level, charging) per battery.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Levels {
    pub single: Option<(i32, bool)>,
    pub left: Option<(i32, bool)>,
    pub right: Option<(i32, bool)>,
    pub case: Option<(i32, bool)>,
}

impl Levels {
    pub fn any(&self) -> bool {
        self.single.is_some() || self.left.is_some() || self.right.is_some() || self.case.is_some()
    }
}

/// One frame for `payload`.
pub fn frame(kind: u8, seq: u8, payload: &[u8]) -> Vec<u8> {
    let mut body = vec![kind, seq];
    body.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    body.extend_from_slice(payload);
    let sum = body.iter().fold(0u8, |a, &b| a.wrapping_add(b));
    body.push(sum);
    let mut out = vec![HEADER];
    for b in body {
        if matches!(b, HEADER | TRAILER | ESCAPE) {
            out.extend_from_slice(&[ESCAPE, b & ESCAPE_MASK]);
        } else {
            out.push(b);
        }
    }
    out.push(TRAILER);
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    pub kind: u8,
    pub seq: u8,
    pub payload: Vec<u8>,
}

/// Takes the next complete frame off the front of `stream` (bytes before it are dropped). None
/// until one is complete; a frame that does not check out is dropped and the next one tried.
pub fn take_message(stream: &mut Vec<u8>) -> Option<Message> {
    loop {
        let start = stream.iter().position(|&b| b == HEADER)?;
        stream.drain(..start);
        let end = stream.iter().position(|&b| b == TRAILER)?;
        let raw: Vec<u8> = stream.drain(..=end).collect();
        let mut body = Vec::with_capacity(raw.len());
        let mut bytes = raw[1..raw.len() - 1].iter();
        while let Some(&b) = bytes.next() {
            body.push(if b == ESCAPE { bytes.next().map_or(0, |&n| n | !ESCAPE_MASK) } else { b });
        }
        if body.len() < 7 {
            continue;
        }
        let (data, sum) = body.split_at(body.len() - 1);
        if data.iter().fold(0u8, |a, &b| a.wrapping_add(b)) != sum[0] {
            continue;
        }
        let length = u32::from_be_bytes([data[2], data[3], data[4], data[5]]) as usize;
        if length != data.len() - 6 {
            continue;
        }
        return Some(Message { kind: data[0], seq: data[1], payload: data[6..].to_vec() });
    }
}

/// The protocol from the init reply's payload.
pub fn version_of(payload: &[u8]) -> Option<Version> {
    match (payload.first(), payload.len()) {
        (Some(&INIT_REPLY), 4) => Some(Version::V1),
        (Some(&INIT_REPLY), 8) => Some(Version::V2),
        _ => None,
    }
}

/// A battery reply or notice into `levels`; the battery it was, or None for any other payload.
pub fn read_battery(version: Version, payload: &[u8], levels: &mut Levels) -> Option<Battery> {
    let replies: [u8; 2] = if version == Version::V1 { [0x11, 0x13] } else { [0x23, 0x25] };
    if payload.len() < 4 || !replies.contains(&payload[0]) {
        return None;
    }
    let level = |at: usize| -> Option<(i32, bool)> {
        let l = *payload.get(at)?;
        (1..=100).contains(&l).then_some((l as i32, payload.get(at + 1) == Some(&1)))
    };
    let battery = battery_of(version, payload[1])?;
    match battery {
        Battery::Single => levels.single = level(2),
        Battery::Case => levels.case = level(2),
        Battery::Buds | Battery::BudsC => {
            if payload.len() < 6 {
                return None;
            }
            (levels.left, levels.right) = (level(2), level(4));
        }
    }
    Some(battery)
}

// ---- the session ------------------------------------------------------------------------------

struct Rfcomm(SOCKET);

impl Drop for Rfcomm {
    fn drop(&mut self) {
        unsafe {
            let _ = closesocket(self.0);
        }
    }
}

fn winsock() -> bool {
    static STARTED: OnceLock<bool> = OnceLock::new();
    *STARTED.get_or_init(|| {
        let mut data = WSADATA::default();
        unsafe { WSAStartup(0x0202, &mut data) == 0 }
    })
}

impl Rfcomm {
    fn open(addr: u64, service: GUID) -> Option<Self> {
        if !winsock() {
            return None;
        }
        let s = Rfcomm(unsafe { socket(AF_BTH as i32, SOCK_STREAM, BTHPROTO_RFCOMM as i32) }.ok()?);
        let timeout = (STEP.as_millis() as u32).to_le_bytes();
        unsafe {
            setsockopt(s.0, SOL_SOCKET, SO_RCVTIMEO, Some(&timeout));
            setsockopt(s.0, SOL_SOCKET, SO_SNDTIMEO, Some(&timeout));
        }
        let to = SOCKADDR_BTH { addressFamily: AF_BTH, btAddr: addr, serviceClassId: service, port: 0 };
        let done = unsafe { connect(s.0, &to as *const SOCKADDR_BTH as *const SOCKADDR, size_of::<SOCKADDR_BTH>() as i32) } == 0;
        done.then_some(s)
    }

    fn send(&self, bytes: &[u8]) -> bool {
        let sent = unsafe { send(self.0, bytes, SEND_RECV_FLAGS(0)) };
        sent == bytes.len() as i32
    }

    /// Bytes received within the socket's timeout: Some(empty) on a timeout, None once closed.
    fn receive(&self) -> Option<Vec<u8>> {
        let mut buf = [0u8; 512];
        match unsafe { recv(self.0, &mut buf, SEND_RECV_FLAGS(0)) } {
            n if n > 0 => Some(buf[..n as usize].to_vec()),
            0 => None,
            _ => {
                let e = unsafe { windows::Win32::Networking::WinSock::WSAGetLastError() };
                (e == windows::Win32::Networking::WinSock::WSAETIMEDOUT).then(Vec::new)
            }
        }
    }
}

/// One exchange: its acknowledgement updates our seq, every command from the device is
/// acknowledged, and what the device sends goes to `on_message` until it returns true or the step
/// times out.
struct Session {
    link: Rfcomm,
    seq: u8,
    stream: Vec<u8>,
}

impl Session {
    fn command(&mut self, payload: &[u8], mut done: impl FnMut(&Message) -> bool) -> bool {
        if !self.link.send(&frame(COMMAND, self.seq, payload)) {
            return false;
        }
        let (mut acked, mut answered) = (false, false);
        let end = Instant::now() + STEP;
        while Instant::now() < end && !(acked && answered) {
            let Some(bytes) = self.link.receive() else { return false };
            self.stream.extend_from_slice(&bytes);
            while let Some(m) = take_message(&mut self.stream) {
                if m.kind == ACK {
                    self.seq = m.seq;
                    acked = true;
                } else if m.kind == COMMAND {
                    if !self.link.send(&frame(ACK, 1u8.wrapping_sub(m.seq), &[])) {
                        return false;
                    }
                    answered |= done(&m);
                }
            }
        }
        answered
    }
}

/// Connects, reads the batteries the model has and disconnects. None when nothing was read.
pub fn read_once(addr: u64, service: GUID, plan: &[Vec<Battery>]) -> Option<Levels> {
    let log = |m: &str| crate::util::debug_log(|| format!("sony {addr:012X}: {m}"));
    let Some(link) = Rfcomm::open(addr, service) else {
        log("no connection");
        return None;
    };
    let mut s = Session { link, seq: 0, stream: Vec::new() };
    let mut version = None;
    if !s.command(&[0x00, 0x00], |m| {
        version = version.or(version_of(&m.payload));
        version.is_some()
    }) {
        log("no init reply");
        return None;
    }
    let version = version?;
    let mut levels = Levels::default();
    for choices in plan {
        for &battery in choices {
            let got = s.command(&battery_request(version, battery), |m| read_battery(version, &m.payload, &mut levels).is_some());
            if got {
                break;
            }
        }
    }
    log(&format!("{version:?} {levels:?}"));
    levels.any().then_some(levels)
}

// ---- the cache --------------------------------------------------------------------------------

#[derive(Default)]
struct Entry {
    levels: Option<Levels>,
    read_at: Option<Instant>,
    failed_at: Option<Instant>,
    reading: bool,
}

fn entries() -> &'static Mutex<HashMap<u64, Entry>> {
    static M: OnceLock<Mutex<HashMap<u64, Entry>>> = OnceLock::new();
    M.get_or_init(Default::default)
}

/// The device's levels while it is connected (Windows says so): read in the background every few
/// minutes; the first read is waited for a moment. None while nothing recent was read.
pub fn levels(addr: u64, service: GUID, name: &str, earbuds: bool) -> Option<Levels> {
    let now = Instant::now();
    let started = {
        let mut m = entries().lock().unwrap_or_else(|e| e.into_inner());
        let e = m.entry(addr).or_default();
        let due = !e.reading
            && e.read_at.is_none_or(|t| now.duration_since(t) >= READ_EVERY)
            && e.failed_at.is_none_or(|t| now.duration_since(t) >= RETRY);
        if due {
            e.reading = true;
            let plan = plan(name, earbuds);
            std::thread::spawn(move || {
                let got = read_once(addr, service, &plan);
                let mut m = entries().lock().unwrap_or_else(|e| e.into_inner());
                // Forgotten meanwhile (disconnected): the reading is not kept.
                let Some(e) = m.get_mut(&addr) else { return };
                e.reading = false;
                match got {
                    Some(l) => (e.levels, e.read_at, e.failed_at) = (Some(l), Some(Instant::now()), None),
                    None => e.failed_at = Some(Instant::now()),
                }
            });
        }
        due && e.levels.is_none()
    };
    let current = || {
        let m = entries().lock().unwrap_or_else(|e| e.into_inner());
        let e = m.get(&addr)?;
        e.read_at.filter(|t| t.elapsed() < KEEP).and(e.levels)
    };
    if started {
        let end = now + FIRST_WAIT;
        while Instant::now() < end {
            if let Some(l) = current() {
                return Some(l);
            }
            if !entries().lock().unwrap_or_else(|e| e.into_inner()).get(&addr).is_some_and(|e| e.reading) {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    current()
}

/// Drops what was read from a device that is no longer connected: after it reconnects (e.g. out
/// of the case after charging) its old levels are not shown.
pub fn forget(addr: u64) {
    entries().lock().unwrap_or_else(|e| e.into_inner()).remove(&addr);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_are_escaped_and_summed() {
        // Init with seq 0: 3E 0C 00 00000002 00 00, checksum 0E.
        assert_eq!(frame(COMMAND, 0, &[0x00, 0x00]), vec![0x3E, 0x0C, 0x00, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x0E, 0x3C]);
        // An acknowledgement whose checksum is 3C is escaped.
        let ack = frame(ACK, 0x3B, &[]);
        assert_eq!(ack, vec![0x3E, 0x01, 0x3B, 0, 0, 0, 0, ESCAPE, 0x3C & ESCAPE_MASK, 0x3C]);
        let mut stream = ack;
        assert_eq!(take_message(&mut stream), Some(Message { kind: ACK, seq: 0x3B, payload: vec![] }));
        assert!(stream.is_empty());
    }

    #[test]
    fn messages_are_taken_off_a_stream() {
        let battery = frame(COMMAND, 1, &[0x23, 0x09, 80, 0, 75, 1]);
        let mut stream = vec![0x00, 0x42]; // noise before the first frame
        stream.extend_from_slice(&frame(ACK, 1, &[]));
        stream.extend_from_slice(&battery[..5]);
        let first = take_message(&mut stream).unwrap();
        assert_eq!((first.kind, first.seq), (ACK, 1));
        assert_eq!(take_message(&mut stream), None); // incomplete
        stream.extend_from_slice(&battery[5..]);
        assert_eq!(take_message(&mut stream).unwrap().payload, vec![0x23, 0x09, 80, 0, 75, 1]);
        // A broken checksum is dropped, the next frame still read.
        let mut bad = frame(COMMAND, 0, &[0x23, 0x0A, 50, 0]);
        let n = bad.len();
        bad[n - 2] ^= 0x01;
        bad.extend_from_slice(&frame(ACK, 0, &[]));
        assert_eq!(take_message(&mut bad).map(|m| m.kind), Some(ACK));
    }

    #[test]
    fn the_init_reply_tells_the_protocol() {
        // WH-1000XM3 01:00:40:10, WF-1000XM5 2.0.1 01:00:03:00:10:04:00:00 (Gadgetbridge).
        assert_eq!(version_of(&[0x01, 0x00, 0x40, 0x10]), Some(Version::V1));
        assert_eq!(version_of(&[0x01, 0x00, 0x03, 0x00, 0x10, 0x04, 0x00, 0x00]), Some(Version::V2));
        assert_eq!(version_of(&[0x01, 0x00]), None);
        assert_eq!(version_of(&[0x23, 0x09, 80, 0]), None);
    }

    #[test]
    fn battery_replies() {
        let mut l = Levels::default();
        // WF-1000XM5: left 80 %, right 75 % charging; then the case at 60 %.
        assert_eq!(read_battery(Version::V2, &[0x23, 0x09, 80, 0, 75, 1], &mut l), Some(Battery::Buds));
        assert_eq!(read_battery(Version::V2, &[0x25, 0x0A, 60, 0], &mut l), Some(Battery::Case));
        assert_eq!(l, Levels { single: None, left: Some((80, false)), right: Some((75, true)), case: Some((60, false)) });
        // A bud not reported (0): unknown, not 0 %.
        assert_eq!(read_battery(Version::V2, &[0x23, 0x01, 0, 0, 40, 0], &mut l), Some(Battery::Buds));
        assert_eq!((l.left, l.right), (None, Some((40, false))));
        // Headphones on protocol 1.
        let mut h = Levels::default();
        assert_eq!(read_battery(Version::V1, &[0x11, 0x00, 70, 1], &mut h), Some(Battery::Single));
        assert_eq!(h.single, Some((70, true)));
        // Other payloads, and the other protocol's codes.
        assert_eq!(read_battery(Version::V2, &[0x13, 0x00, 70, 0], &mut h), None);
        assert_eq!(read_battery(Version::V1, &[0x23, 0x00, 70, 0], &mut h), None);
        assert_eq!(read_battery(Version::V2, &[0x23, 0x09, 80], &mut h), None);
    }

    #[test]
    fn requests_and_plans() {
        assert_eq!(battery_request(Version::V2, Battery::Buds), [0x22, 0x09]);
        assert_eq!(battery_request(Version::V2, Battery::BudsC), [0x22, 0x01]);
        assert_eq!(battery_request(Version::V2, Battery::Case), [0x22, 0x0A]);
        assert_eq!(battery_request(Version::V1, Battery::Buds), [0x10, 0x01]);
        assert_eq!(battery_request(Version::V1, Battery::Case), [0x10, 0x02]);
        assert_eq!(battery_request(Version::V1, Battery::Single), [0x10, 0x00]);
        assert_eq!(plan("WF-1000XM5", true), vec![vec![Battery::Buds, Battery::BudsC], vec![Battery::Case]]);
        assert_eq!(plan("WF-C700N", true), vec![vec![Battery::BudsC], vec![Battery::Case]]);
        assert_eq!(plan("WF-C500", true), vec![vec![Battery::BudsC]]);
        assert_eq!(plan("WH-1000XM5", false), vec![vec![Battery::Single]]);
        assert_eq!(plan("LE_WH-1000XM6", false), vec![vec![Battery::Single]]);
        assert_eq!(plan("ULT WEAR", false), vec![vec![Battery::Single]]);
        assert_eq!(plan("LinkBuds S", true), vec![vec![Battery::Buds, Battery::BudsC], vec![Battery::Case]]);
    }
}
