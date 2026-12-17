//! Turtle Beach Atlas Air (10F5:225E) on its 2.4 GHz transmitter.
//!
//! Protocol as documented by HaloBattery (MIT, github.com/HeyOkay/HaloBattery, providers/turtlebeach.py).
//! Implemented here from those facts; the byte strings are copied from that file:
//!
//!   * Vendor collection FF13:0001, 62-byte output report 06, replies on input report 07 as
//!     `07 <len> 00 <len bytes>`. The payload is a stream of JSON documents.
//!   * Asks: the "SInf" session opener, then the "GSI" record ask (its tail carries the ASCII
//!     "a\0SGSI"). The GSI reply is a document `{"OR":"GSI","KVP":{"240":"<level %>","250":"<1 = charging>",...}}`;
//!     the transmitter may also push `{"UP":"GSI","KVP":{...}}` updates with only the changed keys.
//!   * Key 240 is the battery percentage, key 250 the charging state. Key 220 (name) is not used.
//!   * When the GSI asks are silent, HaloBattery sends a GSI ask with a different token (bytes 12..14
//!     set to 11 01). Here it is sent only after the first two asks got no payload, on a short budget.
//!
//! Only these asks are written, nothing else is sent to the transmitter. No level in the reply means
//! the headset is off or out of range; it is then shown disconnected.
use crate::device::{DeviceKind, DeviceStatus, PollContext};
use crate::hid::{HidColl, HidDev};

const VID: u16 = 0x10F5;
const PID: u16 = 0x225E;
const OUT_LEN: usize = 62;
const REPORT_ID_IN: u8 = 0x07;
const READ_MS: u32 = 60;
const SINF_READS: usize = 10;
const GSI_READS: usize = 16;
const FRESH_SHORT_READS: usize = 5;
/// Hard cap of reads across the asks of one poll (about 2 s at 60 ms).
const TOTAL_READS: usize = 32;
const LEVEL_KEY: &str = "240";
const CHARGING_KEY: &str = "250";
const KEY: &str = "turtlebeach:atlasair";
const NAME: &str = "Turtle Beach Atlas Air";

/// SInf session opener, captured packet 150.
const ASK_SINF: [u8; OUT_LEN] = [
    0x06, 0x18, 0x00, 0x05, 0x5A, 0x14, 0x00, 0x02, 0x99, 0x48, 0x01, 0xC0, 0x4A, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x61,
    0x00, 0x53, 0x49, 0x6E, 0x66, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
];

/// GSI record ask, captured packet 616.
const ASK_GSI: [u8; OUT_LEN] = [
    0x06, 0x18, 0x00, 0x05, 0x5A, 0x14, 0x00, 0x02, 0x99, 0x48, 0x01, 0x44, 0x14, 0x04, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x61,
    0x00, 0x53, 0x47, 0x53, 0x49, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
];

/// The GSI ask with the token a fresh session takes (bytes 12..14 = 11 01 instead of 14 04).
fn ask_gsi_fresh() -> [u8; OUT_LEN] {
    let mut r = ASK_GSI;
    r[12] = 0x11;
    r[13] = 0x01;
    r
}

/// Payload bytes of one input report: `07 <len> 00 <len bytes>`. Anything else yields nothing.
pub fn payload(r: &[u8]) -> &[u8] {
    if r.len() < 3 || r[0] != REPORT_ID_IN {
        return &[];
    }
    let n = (r[1] as usize).min(r.len() - 3);
    &r[3..3 + n]
}

/// Every JSON object in the payload stream, in order. Envelope bytes between documents are skipped.
pub fn json_documents(blob: &[u8]) -> Vec<serde_json::Value> {
    let mut docs = Vec::new();
    let mut i = 0;
    while let Some(off) = blob[i..].windows(2).position(|w| w == b"{\"") {
        let s = i + off;
        let mut depth = 0i32;
        let mut in_str = false;
        let mut esc = false;
        let mut end = None;
        for (j, &c) in blob.iter().enumerate().skip(s) {
            if in_str {
                if esc {
                    esc = false;
                } else if c == b'\\' {
                    esc = true;
                } else if c == b'"' {
                    in_str = false;
                }
            } else if c == b'"' {
                in_str = true;
            } else if c == b'{' {
                depth += 1;
            } else if c == b'}' {
                depth -= 1;
                if depth == 0 {
                    end = Some(j + 1);
                    break;
                }
            } else if c < 0x20 {
                break;
            }
        }
        match end {
            Some(e) => {
                if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&blob[s..e]) {
                    docs.push(v);
                }
                i = e;
            }
            None => i = s + 1,
        }
        if i >= blob.len() {
            break;
        }
    }
    docs
}

/// (level %, charging) from the GSI documents. The newest valid level wins; the newest document that
/// carries key 250 decides charging. A document without a key does not clear the other one.
pub fn status_from_docs(docs: &[serde_json::Value]) -> (Option<i32>, Option<bool>) {
    let mut level = None;
    let mut charging = None;
    for d in docs {
        let kind = d.get("UP").or_else(|| d.get("OR")).and_then(|v| v.as_str());
        if kind != Some("GSI") {
            continue;
        }
        let Some(kvp) = d.get("KVP").and_then(|v| v.as_object()) else { continue };
        if let Some(v) = kvp.get(LEVEL_KEY).and_then(value_as_int).filter(|v| (0..=100).contains(v)) {
            level = Some(v);
        }
        if let Some(v) = kvp.get(CHARGING_KEY) {
            charging = Some(value_as_string(v) == "1");
        }
    }
    (level, charging)
}

fn value_as_string(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn value_as_int(v: &serde_json::Value) -> Option<i32> {
    match v {
        serde_json::Value::String(s) => s.trim().parse().ok(),
        serde_json::Value::Number(n) => n.as_i64().map(|n| n as i32),
        _ => None,
    }
}

/// Runs the asks on one vendor collection and returns (level, charging). `None` level = silent.
fn read(c: &HidColl) -> Option<(i32, bool)> {
    let d = HidDev::open(c)?;
    d.flush();
    let fresh = ask_gsi_fresh();
    let asks: [(&str, &[u8; OUT_LEN], usize); 3] =
        [("SInf", &ASK_SINF, SINF_READS), ("GSI", &ASK_GSI, GSI_READS), ("GSI fresh", &fresh, GSI_READS)];
    let mut budget = TOTAL_READS;
    let mut stream: Vec<u8> = Vec::new();
    let mut payload_seen = false;
    let mut level = None;
    let mut charging = None;
    for (idx, (_tag, request, reads)) in asks.iter().enumerate() {
        if level.is_some() {
            break;
        }
        let mut reads = *reads;
        if idx == 2 && !payload_seen {
            reads = reads.min(FRESH_SHORT_READS);
        }
        if !d.write(*request) {
            return None;
        }
        for _ in 0..reads {
            if budget == 0 {
                break;
            }
            budget -= 1;
            let Some(r) = d.read(READ_MS) else { continue };
            let p = payload(&r);
            if !p.is_empty() {
                payload_seen = true;
                stream.extend_from_slice(p);
                if stream.len() > 8192 {
                    let cut = stream.len() - 8192;
                    stream.drain(..cut);
                }
            }
            let (l, ch) = status_from_docs(&json_documents(&stream));
            if l.is_some() {
                level = l;
                charging = ch;
                break;
            }
        }
    }
    level.map(|l| (l, charging.unwrap_or(false)))
}

pub fn poll(ctx: &mut PollContext) {
    if ctx.is_claimed(VID, PID) {
        return;
    }
    let colls = ctx.find(VID, PID, |c| c.page() == 0xFF13 && c.usage() == 0x0001 && c.out_len() as usize == OUT_LEN && c.in_len() >= 8);
    if colls.is_empty() {
        return;
    }
    let base = DeviceStatus {
        key: KEY.into(),
        name: NAME.into(),
        kind: DeviceKind::Headset,
        via: "2.4 GHz dongle".into(),
        hw: Some((VID, PID)),
        grace_sec: 600,
        ..Default::default()
    };
    let s = match colls.iter().find_map(read) {
        Some((level, charging)) => DeviceStatus { percent: level, charging, ..base },
        None => DeviceStatus { connected: false, ..base },
    };
    ctx.add(s, VID, PID);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(payload: &[u8]) -> Vec<u8> {
        let mut f = vec![REPORT_ID_IN, payload.len() as u8, 0x00];
        f.extend_from_slice(payload);
        f
    }

    #[test]
    fn asks_match_capture_layout() {
        assert_eq!(ASK_SINF.len(), OUT_LEN);
        assert_eq!(ASK_GSI.len(), OUT_LEN);
        assert_eq!(&ASK_GSI[21..28], b"a\0SGSI\0");
        assert_eq!(&ASK_SINF[21..27], b"a\0SInf");
        let f = ask_gsi_fresh();
        assert_eq!(&f[12..14], &[0x11, 0x01]);
        assert_eq!(&f[..12], &ASK_GSI[..12]);
        assert_eq!(&f[14..], &ASK_GSI[14..]);
    }

    #[test]
    fn gsi_level_and_charging_from_frames() {
        let doc = br#"{"OR":"GSI","KVP":{"200":"1","220":"My Headset","240":"86","250":"0"}}"#;
        let mut stream = Vec::new();
        stream.extend_from_slice(&[0x05, 0x5B, 0x01]); // envelope bytes between documents are skipped
        stream.extend_from_slice(payload(&frame(doc)));
        let docs = json_documents(&stream);
        assert_eq!(docs.len(), 1);
        assert_eq!(status_from_docs(&docs), (Some(86), Some(false)));
    }

    #[test]
    fn push_update_keeps_level_and_updates_charging() {
        let a = br#"{"OR":"GSI","KVP":{"240":"40"}}"#;
        let b = br#"{"UP":"GSI","KVP":{"250":"1"}}"#;
        let mut stream = payload(&frame(a)).to_vec();
        stream.extend_from_slice(payload(&frame(b)));
        assert_eq!(status_from_docs(&json_documents(&stream)), (Some(40), Some(true)));
    }

    #[test]
    fn out_of_range_or_missing_level_is_ignored() {
        let doc = br#"{"OR":"GSI","KVP":{"240":"150","250":"1"}}"#;
        let docs = json_documents(payload(&frame(doc)));
        assert_eq!(status_from_docs(&docs), (None, Some(true)));
        let empty: Vec<serde_json::Value> = Vec::new();
        assert_eq!(status_from_docs(&empty), (None, None));
    }

    #[test]
    fn non_frame_reports_are_skipped() {
        assert!(payload(&[0x06, 0x01, 0x00, 0x41]).is_empty());
        // Declared length 16 but only one byte present: take what is there, never read past the report.
        assert_eq!(payload(&[REPORT_ID_IN, 0x10, 0x00, 0x41]), &[0x41]);
    }
}
