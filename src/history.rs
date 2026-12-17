//! Rolling per-device battery history under `%LOCALAPPDATA%\GearBar\history`.
use std::io::Read;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use gearbar::device::DeviceStatus;
use serde_json::{Value, json};

const HISTORY_MAX_POINTS: usize = 500;
const HISTORY_MAX_AGE_MS: u64 = 30 * 24 * 60 * 60 * 1000;
const HISTORY_MIN_GAP_MS: u64 = 20 * 60 * 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Range {
    Day,
    Week,
    Month,
}

impl Range {
    pub fn duration_ms(self) -> u64 {
        match self {
            Self::Day => 24 * 60 * 60 * 1000,
            Self::Week => 7 * 24 * 60 * 60 * 1000,
            Self::Month => 30 * 24 * 60 * 60 * 1000,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Point {
    pub t: u64,
    pub c: i32,
    pub ch: bool,
}

fn root() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("GearBar").join("history"))
}

fn safe_name(key: &str) -> String {
    key.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect()
}

fn path_for(key: &str) -> Option<PathBuf> {
    Some(root()?.join(format!("{}.json", safe_name(key))))
}

pub fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

pub fn push_point(existing: &[Point], capacity: i32, charging: bool, now: u64) -> Vec<Point> {
    let mut hist = existing.to_vec();
    let last = hist.last();
    if last.is_none_or(|last| last.c != capacity || now.saturating_sub(last.t) >= HISTORY_MIN_GAP_MS) {
        hist.push(Point { t: now, c: capacity, ch: charging });
    }
    let cutoff = now.saturating_sub(HISTORY_MAX_AGE_MS);
    hist.retain(|p| p.t >= cutoff);
    if hist.len() > HISTORY_MAX_POINTS {
        hist = hist[hist.len() - HISTORY_MAX_POINTS..].to_vec();
    }
    hist
}

fn decode(bytes: &[u8]) -> Option<Vec<Point>> {
    let rows: Vec<Value> = serde_json::from_slice(bytes).ok()?;
    Some(
        rows.into_iter()
            .filter_map(|row| {
                Some(Point {
                    t: row["t"].as_u64()?,
                    c: row["c"].as_i64().filter(|v| (0..=100).contains(v))? as i32,
                    ch: row["ch"].as_bool().or_else(|| row["ch"].as_i64().map(|v| v != 0)).unwrap_or(false),
                })
            })
            .collect(),
    )
}

pub fn load(key: &str) -> Vec<Point> {
    let Some(path) = path_for(key) else { return Vec::new() };
    let Ok(file) = std::fs::File::open(path) else { return Vec::new() };
    let mut bytes = Vec::new();
    if file.take(256 * 1024).read_to_end(&mut bytes).is_err() {
        return Vec::new();
    }
    decode(&bytes).unwrap_or_default()
}

pub fn save(key: &str, points: &[Point]) {
    let Some(path) = path_for(key) else { return };
    let entries: Vec<_> = points.iter().map(|p| json!({ "t": p.t, "c": p.c, "ch": if p.ch { 1 } else { 0 } })).collect();
    let Ok(bytes) = serde_json::to_vec(&entries) else { return };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let temporary = path.with_extension("tmp");
    if std::fs::write(&temporary, bytes).is_ok() {
        let _ = gearbar::util::replace_file(&temporary, &path);
    }
}

pub fn record(reading: &DeviceStatus, now: u64) {
    if reading.percent < 0 || !reading.connected || reading.asleep {
        return;
    }
    let points = push_point(&load(&reading.key), reading.percent, reading.charging || reading.full, now);
    save(&reading.key, &points);
}

pub fn record_all(readings: &[DeviceStatus]) {
    let now = now_ms();
    for reading in readings {
        record(reading, now);
    }
}

pub fn points_in_range(key: &str, range: Range) -> Vec<Point> {
    let now = now_ms();
    let cutoff = now.saturating_sub(range.duration_ms());
    load(key).into_iter().filter(|p| p.t >= cutoff).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_change_and_heartbeat_then_prunes() {
        let mut points = Vec::new();
        points = push_point(&points, 90, false, 1_000);
        points = push_point(&points, 90, false, 1_000 + 60_000);
        assert_eq!(points.len(), 1);
        points = push_point(&points, 90, false, 1_000 + HISTORY_MIN_GAP_MS);
        assert_eq!(points.len(), 2);
        points = push_point(&points, 89, false, 1_000 + HISTORY_MIN_GAP_MS + 1);
        assert_eq!(points.last().unwrap().c, 89);
        let old = push_point(&points, 50, false, 1_000 + HISTORY_MAX_AGE_MS + 5_000);
        assert!(old.iter().all(|p| p.t >= 1_000 + 5_000));
    }
}
