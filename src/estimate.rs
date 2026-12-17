//! Drain-rate and time-left estimates from rolling battery history.
use crate::history::Point;

const WOBBLE: i32 = 15;

/// Average drain in % per hour while not charging. Returns None until there is enough signal.
pub fn drain_rate_per_hour(history: &[Point]) -> Option<f64> {
    if history.len() < 2 {
        return None;
    }
    let mut total_drop = 0.0;
    let mut total_hours = 0.0;
    for window in history.windows(2) {
        let a = &window[0];
        let b = &window[1];
        if a.ch || b.ch {
            continue;
        }
        let drop = a.c - b.c;
        let hours = (b.t.saturating_sub(a.t)) as f64 / 3_600_000.0;
        if drop < -WOBBLE || hours <= 0.0 || hours > 72.0 {
            continue;
        }
        total_drop += f64::from(drop);
        total_hours += hours;
    }
    if total_drop < 2.0 || total_hours < 0.25 {
        return None;
    }
    Some(total_drop / total_hours)
}

pub fn estimate_hours_left(history: &[Point], current_cap: i32) -> Option<f64> {
    if !(0..=100).contains(&current_cap) {
        return None;
    }
    let rate = drain_rate_per_hour(history)?;
    if rate <= 0.0 {
        return None;
    }
    Some(f64::from(current_cap) / rate)
}

#[allow(dead_code)]
pub fn last_charged_at(history: &[Point]) -> Option<u64> {
    for i in (0..history.len()).rev() {
        if history[i].ch {
            return Some(history[i].t);
        }
        if i > 0 && history[i].c > history[i - 1].c {
            return Some(history[i].t);
        }
    }
    None
}

/// Short label for the flyout: "~4.2 h left", "Charging", or "Need more for runtime".
pub fn time_left_label(history: &[Point], percent: i32, charging: bool, connected: bool, asleep: bool) -> String {
    use gearbar::i18n::{decimal, tr, trf};
    if charging && (connected || asleep) {
        return tr("Charging");
    }
    if !connected && !asleep {
        return tr("disconnected");
    }
    if asleep {
        return tr("asleep");
    }
    // One phrase per language ("{time} left"), so word order and the decimal separator follow it.
    let time = match estimate_hours_left(history, percent) {
        Some(hours) if hours >= 24.0 => format!("~{} {}", decimal(hours / 24.0, 1), tr("d")),
        Some(hours) if hours >= 1.0 => format!("~{} {}", decimal(hours, 1), tr("h")),
        Some(hours) => format!("~{} {}", (hours * 60.0).round().max(1.0) as i32, tr("min")),
        None => return tr("Need more for runtime"),
    };
    trf("{time} left", &[("time", &time)])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pt(t: u64, c: i32, ch: bool) -> Point {
        Point { t, c, ch }
    }

    #[test]
    fn estimates_hours_from_steady_drain() {
        // 20% over 2 hours => 10%/h; at 50% => 5 hours left.
        let history = vec![pt(0, 70, false), pt(3_600_000, 60, false), pt(7_200_000, 50, false)];
        let rate = drain_rate_per_hour(&history).unwrap();
        assert!((rate - 10.0).abs() < 0.01);
        let left = estimate_hours_left(&history, 50).unwrap();
        assert!((left - 5.0).abs() < 0.01);
    }

    #[test]
    fn ignores_charging_intervals() {
        let history = vec![pt(0, 40, true), pt(3_600_000, 80, true), pt(7_200_000, 80, false)];
        assert_eq!(drain_rate_per_hour(&history), None);
    }

    #[test]
    fn needs_enough_signal() {
        let history = vec![pt(0, 90, false), pt(60_000, 89, false)];
        assert_eq!(drain_rate_per_hour(&history), None);
    }

    #[test]
    fn finds_last_charge() {
        let history = vec![pt(0, 50, false), pt(1_000, 80, true), pt(2_000, 75, false)];
        assert_eq!(last_charged_at(&history), Some(1_000));
    }
}
