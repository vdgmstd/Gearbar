use std::io::Read;
use std::path::{Path, PathBuf};

use gearbar::device::{DeviceKind, DeviceStatus};
use serde_json::{Value, json};

const KINDS: [DeviceKind; 9] = [
    DeviceKind::Other,
    DeviceKind::Mouse,
    DeviceKind::Headset,
    DeviceKind::Keyboard,
    DeviceKind::Gamepad,
    DeviceKind::Phone,
    DeviceKind::Microphone,
    DeviceKind::Earbuds,
    DeviceKind::Speaker,
];

/// Its name in GearBar's folder.
pub const FILE: &str = "last-readings.json";
/// More devices than anybody has.
pub const MAX_DEVICES: usize = 128;

fn path() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("GearBar").join(FILE))
}

/// The last known devices, and the keys of those seen online, most recent first (the first of
/// them stay on the taskbar, grey, while nothing is online).
pub fn load() -> (Vec<DeviceStatus>, Vec<String>) {
    path().map(|path| load_file(&path)).unwrap_or_default()
}

pub fn load_file(path: &Path) -> (Vec<DeviceStatus>, Vec<String>) {
    let Ok(file) = std::fs::File::open(path) else { return Default::default() };
    let mut bytes = Vec::new();
    if file.take(512 * 1024).read_to_end(&mut bytes).is_err() {
        return Default::default();
    }
    serde_json::from_slice::<Vec<Value>>(&bytes).map(|rows| decode(&rows)).unwrap_or_default()
}

/// One device, and its rank among those seen online (0 = most recent).
pub fn read_row(row: &Value) -> Option<(DeviceStatus, Option<u64>)> {
    let percent = row["percent"].as_i64().filter(|value| (-1..=100).contains(value))?;
    let level = row["level"].as_str().unwrap_or_default();
    if percent < 0 && level.is_empty() {
        return None;
    }
    let hw = match (row["hw_vid"].as_u64(), row["hw_pid"].as_u64()) {
        (Some(vid), Some(pid)) if vid <= u16::MAX as u64 && pid <= u16::MAX as u64 => Some((vid as u16, pid as u16)),
        _ => None,
    };
    let name = row["name"].as_str()?.to_owned();
    let online = match &row["online"] {
        Value::Number(rank) => Some(rank.as_u64().unwrap_or(u64::MAX)),
        Value::Bool(true) => Some(0), // from 1.0.2 builds
        _ => None,
    };
    let device = DeviceStatus {
        // Collapse historical dual-path keys (ATK mouse vs ATK X1 SE Nearlink) on recall.
        key: crate::compatible::canonical_device_key(row["key"].as_str()?, &name),
        name,
        percent: percent as i32,
        level_text: level.into(),
        via: row["via"].as_str().unwrap_or_default().into(),
        kind: row["kind"].as_u64().and_then(|id| KINDS.get(id as usize)).copied().unwrap_or_default(),
        // Dimmed last-known level; connected stays true so flyout/tooltip say "asleep"
        // (uykuda) until a live poll proves the hardware is gone (then disconnected).
        asleep: true,
        connected: true,
        charging: false,
        hw,
        ..Default::default()
    };
    Some((device, online))
}

pub fn decode(rows: &[Value]) -> (Vec<DeviceStatus>, Vec<String>) {
    let mut online = Vec::new();
    let mut out: Vec<_> = rows
        .iter()
        .take(MAX_DEVICES)
        .filter_map(read_row)
        .map(|(device, rank)| {
            online.extend(rank.map(|rank| (rank, device.key.clone())));
            device
        })
        .collect();
    crate::compatible::collapse_duplicates(&mut out);
    online.sort_by_key(|(rank, _)| *rank);
    let online: Vec<String> = online.into_iter().map(|(_, key)| key).filter(|key| out.iter().any(|reading| &reading.key == key)).collect();
    (out, online)
}

pub fn encode(readings: &[DeviceStatus], online: &[String]) -> Vec<Value> {
    readings
        .iter()
        .take(MAX_DEVICES)
        .map(|reading| {
            let mut row = json!({
                "key": reading.key, "name": reading.name, "via": reading.via,
                "kind": reading.kind as usize, "percent": reading.percent, "level": reading.level_text,
            });
            if let Some((vid, pid)) = reading.hw {
                row["hw_vid"] = json!(vid);
                row["hw_pid"] = json!(pid);
            }
            if let Some(rank) = online.iter().position(|key| key == &reading.key) {
                row["online"] = json!(rank);
            }
            row
        })
        .collect()
}

pub fn save(readings: &[DeviceStatus], online: &[String]) {
    let Some(path) = path() else { return };
    let Ok(bytes) = serde_json::to_vec(&encode(readings, online)) else { return };
    if std::fs::read(&path).ok().as_deref() != Some(bytes.as_slice()) {
        let _ = gearbar::util::write_file(&path, &bytes);
    }
}

/// The devices after a backup was restored: those of the backup and those that are `here` now. What
/// is known now about a device is newer than what the backup says. The battery of the backup's PC may
/// be that of another one; this PC's own shows up by itself.
pub fn restored(now: &[DeviceStatus], backup: Vec<DeviceStatus>, here: impl Fn(&DeviceStatus) -> bool) -> Vec<DeviceStatus> {
    let same = crate::compatible::same_physical_device;
    let mut devices: Vec<DeviceStatus> = now.iter().filter(|device| here(device)).cloned().collect();
    for device in backup {
        if devices.iter().any(|known| same(known, &device)) {
            continue;
        }
        match now.iter().find(|known| same(known, &device)) {
            Some(known) => devices.push(known.clone()),
            None if device.key == crate::support::PC_BATTERY => {}
            None => devices.push(device),
        }
    }
    devices
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(data: &[u8]) -> (Vec<DeviceStatus>, Vec<String>) {
        super::decode(&serde_json::from_slice::<Vec<Value>>(data).unwrap())
    }

    #[test]
    fn recalled_values_start_dimmed_and_never_show_a_charging_state() {
        let data = br#"[{"percent":42,"key":"x","name":"Headset","kind":2,"charging":true,"hw_vid":1386,"hw_pid":1400}]"#;
        let reading = decode(data).0.remove(0);
        assert!(reading.asleep && reading.connected && !reading.charging);
        assert_eq!((reading.percent, reading.kind), (42, DeviceKind::Headset));
        assert_eq!(reading.hw, Some((1386, 1400)));
    }

    #[test]
    fn devices_last_online_are_remembered() {
        let data = br#"[{"percent":42,"key":"a","name":"Headset","kind":2,"online":1},{"percent":7,"key":"b","name":"Mouse","kind":1,"online":0},{"percent":9,"key":"c","name":"Pad","kind":4}]"#;
        let (readings, online) = decode(data);
        assert_eq!(readings.len(), 3);
        // Most recent first, whatever the order of the file.
        assert_eq!(online, vec!["b".to_string(), "a".to_string()]);
    }

    #[test]
    fn a_restored_backup_keeps_what_is_here() {
        let device =
            |key: &str, percent, connected| DeviceStatus { key: key.into(), name: key.into(), percent, connected, ..Default::default() };
        let now = [device("here", 80, true), device("off", 70, false), device("gone", 60, false)];
        let backup = vec![device("here", 1, true), device("off", 2, true), device("other", 3, true), device("system:battery", 4, true)];
        let devices = restored(&now, backup, |device| device.connected);
        let found: Vec<_> = devices.iter().map(|d| (d.key.as_str(), d.percent)).collect();
        assert_eq!(found, [("here", 80), ("off", 70), ("other", 3)]);
    }
}
