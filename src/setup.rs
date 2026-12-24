//! Unknown-device setup: guided capture, local profiles, and poll integration.
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use gearbar::device::{DeviceKind, DeviceStatus, PollContext};
use gearbar::hid::{self, HidColl, HidDev};
use gearbar::util::guess_kind;
use serde_json::{Value, json};

/// Seconds spent listening for HID battery reports after the guided plug-in step.
pub const CAPTURE_SECS: u64 = 20;
const FEATURE_IDS: [u8; 8] = [1, 2, 3, 4, 5, 6, 7, 8];
const FEATURE_LENGTHS: [usize; 3] = [8, 16, 32];

#[derive(Clone, Debug)]
pub struct CapturedFrame {
    pub vid: u16,
    pub pid: u16,
    pub page: u16,
    pub usage: u16,
    pub iface: i32,
    pub kind: &'static str,
    pub report_id: u8,
    pub bytes: Vec<u8>,
    pub count: u32,
}

#[derive(Clone, Debug)]
pub struct DeviceProfile {
    pub key: String,
    pub name: String,
    pub vid: u16,
    pub pid: u16,
    pub page: u16,
    pub usage: u16,
    pub iface: i32,
    pub kind: String,
    pub report_id: u8,
    pub offset: usize,
    /// Multiply the raw byte by this, then clamp 0..=100. 1 = plain percent.
    pub scale: f64,
    pub device_kind: DeviceKind,
}

fn profiles_path() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("GearBar").join("device-profiles.json"))
}

fn is_vendor(page: u16) -> bool {
    page >= 0xff00
}
fn is_input_busy(page: u16) -> bool {
    matches!(page, 0x01 | 0x07 | 0x0c | 0x0d)
}

pub fn load_profiles() -> Vec<DeviceProfile> {
    let Some(path) = profiles_path() else { return Vec::new() };
    let Ok(file) = std::fs::File::open(path) else { return Vec::new() };
    let mut bytes = Vec::new();
    if file.take(512 * 1024).read_to_end(&mut bytes).is_err() {
        return Vec::new();
    }
    let Ok(rows) = serde_json::from_slice::<Vec<Value>>(&bytes) else { return Vec::new() };
    rows.into_iter()
        .filter_map(|row| {
            Some(DeviceProfile {
                key: row["key"].as_str()?.into(),
                name: row["name"].as_str()?.into(),
                vid: row["vid"].as_u64()? as u16,
                pid: row["pid"].as_u64()? as u16,
                page: row["page"].as_u64()? as u16,
                usage: row["usage"].as_u64().unwrap_or(0) as u16,
                iface: row["iface"].as_i64().unwrap_or(-1) as i32,
                kind: row["kind"].as_str().unwrap_or("input").into(),
                report_id: row["report_id"].as_u64().unwrap_or(0) as u8,
                offset: row["offset"].as_u64()? as usize,
                scale: row["scale"].as_f64().unwrap_or(1.0),
                device_kind: match row["device_kind"].as_str().unwrap_or("other") {
                    "mouse" => DeviceKind::Mouse,
                    "headset" => DeviceKind::Headset,
                    "keyboard" => DeviceKind::Keyboard,
                    "gamepad" => DeviceKind::Gamepad,
                    _ => DeviceKind::Other,
                },
            })
        })
        .collect()
}

pub fn save_profiles(profiles: &[DeviceProfile]) -> bool {
    let Some(path) = profiles_path() else { return false };
    let rows: Vec<_> = profiles
        .iter()
        .map(|p| {
            json!({
                "key": p.key, "name": p.name, "vid": p.vid, "pid": p.pid,
                "page": p.page, "usage": p.usage, "iface": p.iface, "kind": p.kind,
                "report_id": p.report_id, "offset": p.offset, "scale": p.scale,
                "device_kind": match p.device_kind {
                    DeviceKind::Mouse => "mouse", DeviceKind::Headset => "headset",
                    DeviceKind::Keyboard => "keyboard", DeviceKind::Gamepad => "gamepad",
                    _ => "other",
                },
            })
        })
        .collect();
    let Ok(bytes) = serde_json::to_vec_pretty(&rows) else { return false };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let temporary = path.with_extension("tmp");
    std::fs::write(&temporary, bytes).is_ok() && gearbar::util::replace_file(&temporary, &path).is_ok()
}

pub fn upsert_profile(profile: DeviceProfile) -> bool {
    let mut profiles = load_profiles();
    if let Some(existing) = profiles.iter_mut().find(|p| p.key == profile.key) {
        *existing = profile;
    } else {
        profiles.push(profile);
    }
    save_profiles(&profiles)
}

fn frame_key(c: &HidColl, kind: &str, report_id: u8, bytes: &[u8]) -> String {
    format!(
        "{:04X}:{:04X}:{:04X}:{:04X}:{}:{}:{}",
        c.vid,
        c.pid,
        c.page(),
        c.usage(),
        kind,
        report_id,
        bytes.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join("")
    )
}

/// Lamp arrays, and ITE's lighting chips on motherboards: no battery there, and reading an unknown
/// report from such a chip is not known to be harmless.
fn is_lighting(vid: u16, page: u16) -> bool {
    page == 0x59 || vid == 0x048D
}

/// Captures distinct frames for [`CAPTURE_SECS`] seconds. Safe: no writes on mouse/keyboard/media collections.
/// `on_progress` receives elapsed seconds (0..=CAPTURE_SECS) about once per second.
pub fn capture(on_progress: Option<&dyn Fn(u32)>) -> Vec<CapturedFrame> {
    let collections = hid::enum_hid();
    let known: BTreeSet<_> = gearbar::device::poll_all_devices().into_iter().filter_map(|d| d.hw).collect();
    let candidates: Vec<_> = collections
        .into_iter()
        .filter(|c| !known.contains(&(c.vid, c.pid)))
        .filter(|c| !is_lighting(c.vid, c.page()))
        .filter(|c| is_vendor(c.page()) || (!is_input_busy(c.page()) && (c.in_len() >= 8 || c.feat_len() >= 8)))
        .take(16)
        .collect();

    let mut frames: BTreeMap<String, CapturedFrame> = BTreeMap::new();
    let end = Instant::now() + Duration::from_secs(CAPTURE_SECS);
    let mut next_progress = Instant::now();
    let mut next_feature = Instant::now();

    while Instant::now() < end {
        if let Some(cb) = on_progress
            && Instant::now() >= next_progress
        {
            let left = end.saturating_duration_since(Instant::now()).as_secs() as u32;
            cb(CAPTURE_SECS as u32 - left.min(CAPTURE_SECS as u32));
            next_progress = Instant::now() + Duration::from_secs(1);
        }
        let poll_features = Instant::now() >= next_feature;
        if poll_features {
            next_feature = Instant::now() + Duration::from_millis(800);
        }

        for collection in &candidates {
            if is_vendor(collection.page())
                && let Some(dev) = HidDev::open_read_only(collection)
                && let Some(report) = dev.read(80)
            {
                record(&mut frames, collection, "input", report.first().copied().unwrap_or(0), &report);
            }
            if poll_features
                && collection.feat_len() > 0
                && let Some(dev) = HidDev::open_feature_only(collection)
            {
                for &id in &FEATURE_IDS {
                    for &len in &FEATURE_LENGTHS {
                        if len > collection.feat_len() as usize {
                            continue;
                        }
                        if let Some(report) = dev.get_feature_exact(id, len) {
                            record(&mut frames, collection, "feature", id, &report);
                        }
                    }
                }
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    if let Some(cb) = on_progress {
        cb(CAPTURE_SECS as u32);
    }
    let mut out: Vec<_> = frames.into_values().collect();
    out.sort_by_key(|frame| std::cmp::Reverse(frame.count));
    out
}

fn record(frames: &mut BTreeMap<String, CapturedFrame>, c: &HidColl, kind: &'static str, report_id: u8, bytes: &[u8]) {
    if bytes.is_empty() || bytes.len() > 64 {
        return;
    }
    let key = frame_key(c, kind, report_id, bytes);
    if let Some(existing) = frames.get_mut(&key) {
        existing.count = existing.count.saturating_add(1);
    } else {
        frames.insert(
            key,
            CapturedFrame {
                vid: c.vid,
                pid: c.pid,
                page: c.page(),
                usage: c.usage(),
                iface: c.iface,
                kind,
                report_id,
                bytes: bytes.to_vec(),
                count: 1,
            },
        );
    }
}

/// Suggest byte offsets whose value is within 0..=100 and close to `percent`.
pub fn suggest_offsets(frame: &CapturedFrame, percent: i32) -> Vec<(usize, f64)> {
    let mut out = Vec::new();
    for (offset, &byte) in frame.bytes.iter().enumerate() {
        if byte == 0 || byte > 100 {
            continue;
        }
        let scale = if percent > 0 { f64::from(percent) / f64::from(byte) } else { 1.0 };
        let scaled = (f64::from(byte) * scale).round() as i32;
        if (scaled - percent).abs() <= 2 {
            out.push((offset, if (scale - 1.0).abs() < 0.05 { 1.0 } else { scale }));
        } else if byte as i32 == percent {
            out.push((offset, 1.0));
        }
    }
    if out.is_empty() {
        for (offset, &byte) in frame.bytes.iter().enumerate() {
            if (1..=100).contains(&byte) {
                out.push((offset, 1.0));
            }
        }
    }
    out
}

pub fn profile_from_frame(frame: &CapturedFrame, name: &str, offset: usize, scale: f64) -> DeviceProfile {
    let product = format!("{:04X}:{:04X}", frame.vid, frame.pid);
    DeviceProfile {
        key: format!("setup:{}:{}", product.to_ascii_lowercase(), offset),
        name: if name.trim().is_empty() { format!("Device {product}") } else { name.trim().into() },
        vid: frame.vid,
        pid: frame.pid,
        page: frame.page,
        usage: frame.usage,
        iface: frame.iface,
        kind: frame.kind.into(),
        report_id: frame.report_id,
        offset,
        scale,
        device_kind: guess_kind(name),
    }
}

fn read_profile(profile: &DeviceProfile, coll: &HidColl) -> Option<i32> {
    let bytes = if profile.kind == "feature" {
        let dev = HidDev::open_feature_only(coll)?;
        let len = (profile.offset + 1).max(8).min(coll.feat_len().max(1) as usize);
        dev.get_feature_exact(profile.report_id, len)?
    } else {
        let dev = HidDev::open_read_only(coll)?;
        let end = Instant::now() + Duration::from_millis(400);
        loop {
            if Instant::now() >= end {
                return None;
            }
            if let Some(report) = dev.read(100)
                && (report.first().copied().unwrap_or(0) == profile.report_id || profile.report_id == 0)
            {
                break report;
            }
        }
    };
    let raw = *bytes.get(profile.offset)? as f64;
    let percent = (raw * profile.scale).round() as i32;
    (0..=100).contains(&percent).then_some(percent)
}

/// Polls saved local profiles for devices not claimed by native drivers.
pub fn poll(ctx: &mut PollContext) {
    for profile in load_profiles() {
        if ctx.is_claimed(profile.vid, profile.pid) {
            continue;
        }
        let colls = ctx.find(profile.vid, profile.pid, |c| {
            c.page() == profile.page
                && (profile.usage == 0 || c.usage() == profile.usage)
                && (profile.iface < 0 || c.iface == profile.iface)
        });
        let Some(percent) = colls.iter().find_map(|c| read_profile(&profile, c)) else { continue };
        ctx.add(
            DeviceStatus {
                key: profile.key.clone(),
                name: profile.name.clone(),
                kind: profile.device_kind,
                via: gearbar::i18n::tr("Local setup"),
                percent,
                hw: Some((profile.vid, profile.pid)),
                grace_sec: 300,
                ..Default::default()
            },
            profile.vid,
            profile.pid,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lighting_is_not_captured() {
        assert!(is_lighting(0x048D, 0xFF89) && is_lighting(0x1532, 0x59));
        assert!(!is_lighting(0x1532, 0xFF00));
    }

    #[test]
    fn suggests_plain_percent_offset() {
        let frame = CapturedFrame {
            vid: 0x1234,
            pid: 0x5678,
            page: 0xff00,
            usage: 1,
            iface: 1,
            kind: "feature",
            report_id: 3,
            bytes: vec![3, 0, 0, 42, 0],
            count: 2,
        };
        let hits = suggest_offsets(&frame, 42);
        assert!(hits.iter().any(|(o, s)| *o == 3 && (*s - 1.0).abs() < 0.01));
    }

    #[test]
    fn builds_stable_profile_key() {
        let frame = CapturedFrame {
            vid: 0xABCD,
            pid: 0xEF01,
            page: 0xff02,
            usage: 2,
            iface: 0,
            kind: "input",
            report_id: 8,
            bytes: vec![8, 50],
            count: 1,
        };
        let profile = profile_from_frame(&frame, "Test Mouse", 1, 1.0);
        assert_eq!(profile.key, "setup:abcd:ef01:1");
        assert_eq!(profile.device_kind, DeviceKind::Mouse);
    }
}
