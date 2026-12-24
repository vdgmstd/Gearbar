//! Rolling per-device battery history under `%LOCALAPPDATA%\GearBar\history`.
use std::io::Read;
use std::path::{Path, PathBuf};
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

/// The history's folder in GearBar's folder.
pub const FOLDER: &str = "history";

fn root() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("GearBar").join(FOLDER))
}

/// The name of a device's history file (without ".json").
pub fn safe_name(key: &str) -> String {
    key.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect()
}

/// Whether `name` can be a device's history file (without ".json").
pub fn is_name(name: &str) -> bool {
    !name.is_empty() && safe_name(name) == name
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
    pruned(hist, now)
}

/// Without what is too old or too much.
fn pruned(mut hist: Vec<Point>, now: u64) -> Vec<Point> {
    let cutoff = now.saturating_sub(HISTORY_MAX_AGE_MS);
    hist.retain(|p| p.t >= cutoff);
    if hist.len() > HISTORY_MAX_POINTS {
        hist = hist[hist.len() - HISTORY_MAX_POINTS..].to_vec();
    }
    hist
}

/// The points of two histories of one device in order of time; none of `other` lies in the future.
pub fn merged(points: &[Point], other: &[Point], now: u64) -> Vec<Point> {
    let mut all: Vec<Point> = points.iter().chain(other.iter().filter(|point| point.t <= now)).cloned().collect();
    all.sort_by_key(|point| point.t);
    all.dedup_by_key(|point| point.t);
    pruned(all, now)
}

/// One point of a history file; None when a value is missing or wrong.
pub fn read_point(row: &Value) -> Option<Point> {
    Some(Point {
        t: row["t"].as_u64()?,
        c: row["c"].as_i64().filter(|v| (0..=100).contains(v))? as i32,
        ch: match &row["ch"] {
            Value::Null => false,
            value => value.as_bool().or_else(|| value.as_i64().map(|v| v != 0))?,
        },
    })
}

pub fn to_json(points: &[Point]) -> Value {
    points.iter().map(|p| json!({ "t": p.t, "c": p.c, "ch": if p.ch { 1 } else { 0 } })).collect()
}

fn decode(bytes: &[u8]) -> Option<Vec<Point>> {
    let rows: Vec<Value> = serde_json::from_slice(bytes).ok()?;
    Some(rows.iter().filter_map(read_point).collect())
}

pub fn load(key: &str) -> Vec<Point> {
    path_for(key).map(|path| load_file(&path)).unwrap_or_default()
}

pub fn load_file(path: &Path) -> Vec<Point> {
    let Ok(file) = std::fs::File::open(path) else { return Vec::new() };
    let mut bytes = Vec::new();
    if file.take(256 * 1024).read_to_end(&mut bytes).is_err() {
        return Vec::new();
    }
    decode(&bytes).unwrap_or_default()
}

pub fn save(key: &str, points: &[Point]) {
    let Some(path) = path_for(key) else { return };
    let _ = gearbar::util::write_file(&path, to_json(points).to_string().as_bytes());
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

    #[test]
    fn two_histories_become_one() {
        let points = |times: &[u64]| times.iter().map(|&t| Point { t, c: 50, ch: false }).collect::<Vec<_>>();
        let both = merged(&points(&[10, 30]), &points(&[5, 10, 20, 99]), 40);
        assert_eq!(both, points(&[5, 10, 20, 30]));
        let now = HISTORY_MAX_AGE_MS + 20;
        assert_eq!(merged(&points(&[10, 30]), &[], now), points(&[30]));
    }
}
