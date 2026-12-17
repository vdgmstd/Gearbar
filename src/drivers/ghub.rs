//! Logitech G HUB local WebSocket API (`ws://127.0.0.1:9010`).
//!
//! Loopback only, subprotocol `json`: GET `/devices/list`, then GET `/battery/{id}/state`.
//! Keys keep their historical format so merge/collapse treat G HUB as a foreign Logitech path.
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

use serde_json::{Value, json};

use crate::device::{DeviceKind, DeviceStatus};

const HOST: &str = "127.0.0.1";
const PORT: u16 = 9010;
const TIMEOUT: Duration = Duration::from_millis(3000);
const MAX_JSON: usize = 1024 * 1024;
const WS_GUID: &[u8] = b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

/// SHA-1 for the WebSocket accept key (RFC 6455).
fn sha1(message: &[u8]) -> [u8; 20] {
    fn f(t: u32, b: u32, c: u32, d: u32) -> u32 {
        match t {
            0..=19 => (b & c) | ((!b) & d),
            20..=39 => b ^ c ^ d,
            40..=59 => (b & c) | (b & d) | (c & d),
            _ => b ^ c ^ d,
        }
    }
    fn k(t: u32) -> u32 {
        match t {
            0..=19 => 0x5A827999,
            20..=39 => 0x6ED9EBA1,
            40..=59 => 0x8F1BBCDC,
            _ => 0xCA62C1D6,
        }
    }
    let bit_len = (message.len() as u64) * 8;
    let mut data = message.to_vec();
    data.push(0x80);
    while (data.len() % 64) != 56 {
        data.push(0);
    }
    data.extend_from_slice(&bit_len.to_be_bytes());
    let mut h = [0x67452301u32, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0];
    for chunk in data.as_chunks::<64>().0 {
        let mut w = [0u32; 80];
        for (word, bytes) in w.iter_mut().zip(chunk.as_chunks::<4>().0) {
            *word = u32::from_be_bytes(*bytes);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h[0], h[1], h[2], h[3], h[4]);
        for (t, &word) in (0u32..).zip(&w) {
            let temp = a.rotate_left(5).wrapping_add(f(t, b, c, d)).wrapping_add(e).wrapping_add(k(t)).wrapping_add(word);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }
    let mut out = [0u8; 20];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

fn b64(bytes: &[u8]) -> String {
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(T[((n >> 18) & 63) as usize] as char);
        out.push(T[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 { T[((n >> 6) & 63) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[(n & 63) as usize] as char } else { '=' });
    }
    out
}

fn random_key() -> [u8; 16] {
    let mut key = [0u8; 16];
    let tick = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    for (i, byte) in key.iter_mut().enumerate() {
        *byte = ((tick >> (i * 8)) ^ ((i as u128 + 1) * 0x9E37)) as u8;
    }
    key
}

struct Socket {
    stream: TcpStream,
}

impl Socket {
    fn connect() -> Option<Self> {
        let mut stream = TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], PORT)), TIMEOUT).ok()?;
        stream.set_read_timeout(Some(TIMEOUT)).ok()?;
        stream.set_write_timeout(Some(TIMEOUT)).ok()?;
        let key = b64(&random_key());
        let req = format!(
            "GET / HTTP/1.1\r\nHost: {HOST}:{PORT}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Protocol: json\r\n\r\n"
        );
        stream.write_all(req.as_bytes()).ok()?;
        let mut header = Vec::new();
        let mut buf = [0u8; 1];
        while header.len() < 8192 {
            if stream.read(&mut buf).ok()? == 0 {
                return None;
            }
            header.push(buf[0]);
            if header.ends_with(b"\r\n\r\n") {
                break;
            }
        }
        let text = String::from_utf8_lossy(&header);
        if !text.starts_with("HTTP/1.1 101") {
            return None;
        }
        let accept = text.lines().find_map(|line| {
            let (name, value) = line.split_once(':')?;
            (name.eq_ignore_ascii_case("Sec-WebSocket-Accept")).then(|| value.trim().to_owned())
        })?;
        let mut material = Vec::with_capacity(key.len() + WS_GUID.len());
        material.extend_from_slice(key.as_bytes());
        material.extend_from_slice(WS_GUID);
        if accept != b64(&sha1(&material)) {
            return None;
        }
        Some(Self { stream })
    }

    fn send_text(&mut self, payload: &str) -> Option<()> {
        let data = payload.as_bytes();
        if data.len() > MAX_JSON {
            return None;
        }
        let mut frame = Vec::with_capacity(2 + 4 + data.len());
        frame.push(0x81); // FIN + text
        let mask = random_key();
        let mask = [mask[0], mask[1], mask[2], mask[3]];
        if data.len() < 126 {
            frame.push(0x80 | data.len() as u8);
        } else if data.len() <= 0xFFFF {
            frame.push(0x80 | 126);
            frame.extend_from_slice(&(data.len() as u16).to_be_bytes());
        } else {
            return None;
        }
        frame.extend_from_slice(&mask);
        frame.extend(data.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
        self.stream.write_all(&frame).ok()
    }

    fn recv_text(&mut self) -> Option<String> {
        let mut header = [0u8; 2];
        self.stream.read_exact(&mut header).ok()?;
        let opcode = header[0] & 0x0F;
        if opcode == 0x8 {
            return None; // close
        }
        if opcode != 0x1 && opcode != 0x0 {
            return None;
        }
        let masked = header[1] & 0x80 != 0;
        let mut len = (header[1] & 0x7F) as usize;
        if len == 126 {
            let mut ext = [0u8; 2];
            self.stream.read_exact(&mut ext).ok()?;
            len = u16::from_be_bytes(ext) as usize;
        } else if len == 127 {
            return None;
        }
        if len > MAX_JSON {
            return None;
        }
        let mask = if masked {
            let mut m = [0u8; 4];
            self.stream.read_exact(&mut m).ok()?;
            Some(m)
        } else {
            None
        };
        let mut payload = vec![0u8; len];
        self.stream.read_exact(&mut payload).ok()?;
        if let Some(m) = mask {
            for (i, b) in payload.iter_mut().enumerate() {
                *b ^= m[i % 4];
            }
        }
        String::from_utf8(payload).ok()
    }
}

fn msg_id() -> String {
    let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(1);
    format!(
        "{:08x}-{:04x}-4{:03x}-a{:03x}-{:012x}",
        (n >> 96) as u32,
        (n >> 80) as u16,
        ((n >> 64) as u16) & 0x0FFF,
        ((n >> 48) as u16) & 0x0FFF,
        n as u64 & 0xFFFF_FFFF_FFFF
    )
}

fn get(socket: &mut Socket, path: &str) -> Option<Value> {
    let body = json!({
        "msgId": msg_id(),
        "verb": "GET",
        "path": path,
    });
    socket.send_text(&body.to_string())?;
    for _ in 0..32 {
        let text = socket.recv_text()?;
        let value: Value = serde_json::from_str(&text).ok()?;
        if value["path"].as_str() == Some(path) {
            return Some(value);
        }
    }
    None
}

fn kind_of(device_type: &str) -> DeviceKind {
    match device_type {
        "MOUSE" => DeviceKind::Mouse,
        "KEYBOARD" => DeviceKind::Keyboard,
        "HEADSET" => DeviceKind::Headset,
        "GAMEPAD" => DeviceKind::Gamepad,
        _ => DeviceKind::Other,
    }
}

fn device_key(pid: i64, device_type: &str, name: &str, path: &str, id: &str) -> String {
    if pid == 0x0ABA {
        return "headset".into();
    }
    if pid == 0x0AD8 {
        return "headset:logitech-g735".into();
    }
    if device_type == "MOUSE" && (pid == 0x4074 || pid == 0xC53F || name.to_ascii_lowercase().contains("g305")) {
        return "logitech:g305".into();
    }
    format!("ghub:{}", if path.is_empty() { id } else { path })
}

fn parse_device(device: &Value, socket: &mut Socket) -> Option<DeviceStatus> {
    if device["capabilities"]["hasBatteryStatus"].as_bool() != Some(true) {
        return None;
    }
    let id = device["id"].as_str().filter(|s| !s.is_empty())?;
    let device_type = device["deviceType"].as_str().unwrap_or("");
    let pid = device["pid"].as_i64().or_else(|| device["pid"].as_u64().map(|v| v as i64)).unwrap_or(-1);
    let name = device["extendedDisplayName"].as_str().or_else(|| device["displayName"].as_str()).unwrap_or("Logitech");
    let path = device["path"].as_str().unwrap_or("");
    let key = device_key(pid, device_type, name, path, id);
    let kind = kind_of(device_type);
    let state = device["state"].as_str().unwrap_or("");
    if state == "INACTIVE" || state == "DISCONNECTED" {
        return None;
    }
    let result = get(socket, &format!("/battery/{}/state", urlencoding_lite(id)))?;
    if result["result"]["code"].as_str() != Some("SUCCESS") {
        return None;
    }
    let payload = &result["payload"];
    let percent = payload["percentage"].as_f64().filter(|v| (0.0..=100.0).contains(v))?;
    let charging = payload["charging"].as_bool() == Some(true) || payload["chargeStatus"].as_str() == Some("CHARGING");
    Some(DeviceStatus {
        key,
        name: name.into(),
        via: "G HUB".into(),
        kind,
        percent: percent.round_ties_even() as i32,
        charging,
        hw: (pid >= 0).then_some((0x046D, pid as u16)),
        ..Default::default()
    })
}

/// Minimal path escape for G HUB device ids (alnum, `-`, `_` pass through).
fn urlencoding_lite(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for b in value.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Poll G HUB when the local API is listening. Empty when G HUB is off or the handshake fails.
pub fn poll_readings() -> Vec<DeviceStatus> {
    let mut socket = match Socket::connect() {
        Some(s) => s,
        None => return Vec::new(),
    };
    let listing = match get(&mut socket, "/devices/list") {
        Some(v) => v,
        None => return Vec::new(),
    };
    let Some(devices) = listing["payload"]["deviceInfos"].as_array() else {
        return Vec::new();
    };
    devices.iter().filter_map(|device| parse_device(device, &mut socket)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn websocket_accept_matches_rfc_sample() {
        // RFC 6455 example key.
        let key = "dGhlIHNhbXBsZSBub25jZQ==";
        let mut material = Vec::new();
        material.extend_from_slice(key.as_bytes());
        material.extend_from_slice(WS_GUID);
        assert_eq!(b64(&sha1(&material)), "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
    }

    #[test]
    fn maps_special_logitech_keys() {
        assert_eq!(device_key(0x0ABA, "HEADSET", "PRO X", "", "id"), "headset");
        assert_eq!(device_key(0x0AD8, "HEADSET", "G735", "", "id"), "headset:logitech-g735");
        assert_eq!(device_key(0xC53F, "MOUSE", "G305", "p", "id"), "logitech:g305");
        assert_eq!(device_key(0x1234, "MOUSE", "X", "abc", "id"), "ghub:abc");
    }
}
