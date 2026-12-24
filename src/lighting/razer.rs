//! Razer lights: the extended matrix commands (class 0F) of the 90-byte protocol in
//! `crate::drivers::razer`.
//!
//!   0F 80  [00]                                     the regions: 5-byte records, [0] = LED id, 0 ends
//!   0F 81  [LED]                                    the effects of a region from args[1]
//!   0F 82  [00 LED]                                 the effect shown
//!   0F 02  [00 LED 01 00 00 01 R G B]               one colour
//!          [00 LED 02 01 00 01 R G B]               breathing
//!          [00 LED 03 00 00 00]                     spectrum
//!   0F 04  [00 LED level]                           brightness, 0-FF
//!   0F 03  [00 00 row first last R G B ...]         colours of single lamps (`scenes`)
//!   0F 02  [00 00 08 00 ...]                        shows them
//!
//! args[0] = 00 is the volatile slot. The saved one (01) is never written, and neither is effect 00
//! ("none"): after it a Basilisk V3 was missing from Windows until it was plugged in again
//! (github.com/openrazer/openrazer/pull/2156). Off is brightness 0.
//!
//! Facts from OpenRazer (GPL-2.0+, driver/razerchromacommon.c) and OpenRGB (GPL-2.0+,
//! RazerController.cpp); implemented here from those facts. Checked on a BlackWidow V4 Pro and a
//! Basilisk V3 Pro on its receiver.
use std::time::{Duration, Instant};

use super::scenes::{self, Lamp};
use super::stage::Painter;
use super::{Driver, Effect, Kind, Look, Shown, Target, key_of, keys};
use crate::drivers::razer::{self, Answer};
use crate::hid::{self, HidColl, HidDev};
use crate::util::Deadline;

pub(super) const DRIVER: Driver =
    Driver { find, show, holds, again: Some(|target, look| show(target, look, true)), blind: |_| false, dims: |_| true, open: Some(open) };

const VID: u16 = 0x1532;
const SAVED_NOT: u8 = 0x00;
/// The effect a program streaming colours (Synapse) leaves on.
const CUSTOM: u8 = 0x08;

/// Products both projects agree on, by transaction id.
const TID_1F: &[u16] = &[
    0x0228, 0x0258, 0x025D, 0x025E, 0x0282, 0x0287, 0x028D, 0x028F, 0x0294, 0x02A1, 0x02A2, 0x02A3, 0x02A5, 0x02D4, 0x02D7, 0x022B, 0x0244,
    0x006C, 0x0086, 0x0088, 0x008D, 0x008F, 0x0090, 0x0091, 0x0099, 0x00A3, 0x00A7, 0x00A8, 0x00AA, 0x00AB, 0x00AF, 0x00B0, 0x00B9, 0x00CB,
    0x00CC, 0x00CD, 0x00D6, 0x00D7, 0x0F0D, 0x0F13, 0x0F19, 0x0F1D, 0x0F20, 0x0F28, 0x0F2B,
];
const TID_3F: &[u16] = &[
    0x021E, 0x0226, 0x0227, 0x022A, 0x023F, 0x0243, 0x024E, 0x0257, 0x025A, 0x0A24, 0x0059, 0x005A, 0x005C, 0x0060, 0x0064, 0x0065, 0x006A,
    0x006B, 0x006E, 0x006F, 0x0070, 0x0071, 0x0072, 0x0073, 0x0078, 0x007A, 0x007B, 0x007C, 0x007D, 0x008A, 0x0C01, 0x0C02, 0x0C04, 0x0C05,
    0x0F08, 0x0F09, 0x0517, 0x0518, 0x007E,
];
const WIRELESS_KEYBOARDS: u8 = 0x9F;
const TID_9F: &[u16] = &[0x0271, 0x02D2, 0x02D5, 0x0290, 0x0296];

fn transaction_id(pid: u16) -> Option<u8> {
    [(TID_1F, 0x1F), (TID_3F, 0x3F), (TID_9F, WIRELESS_KEYBOARDS)].into_iter().find(|(pids, _)| pids.contains(&pid)).map(|(_, tid)| tid)
}

/// The last gate before the device: only the commands above, never a saved slot, an effect that
/// is not ours, or a size that does not fit.
fn allowed(id: u8, size: u8, args: &[u8]) -> bool {
    let volatile = args.first() == Some(&SAVED_NOT);
    match id {
        0x80 | 0x81 => true,
        0x82 | 0x84 => volatile,
        0x02 => volatile && args.len() == size as usize && matches!((args.get(2), size), (Some(1 | 2), 9) | (Some(3), 6)),
        0x04 => volatile && args.len() == 3 && size == 3,
        _ => false,
    }
}

fn ask(d: &HidDev, tid: u8, id: u8, size: u8, args: &[u8]) -> (Answer, Vec<u8>) {
    if !allowed(id, size, args) {
        return (Answer::No, vec![]);
    }
    razer::lighting(d, tid, 0x0F, id, size, args)
}

/// A 0-255 brightness in percent, at least 1.
fn percent(level: u8) -> u8 {
    ((u32::from(level) * 100 + 127) / 255).max(1) as u8
}

/// LED ids of a region list.
fn regions(reply: &[u8]) -> Vec<u8> {
    let mut leds: Vec<u8> = reply.as_chunks::<5>().0.iter().map(|record| record[0]).take_while(|&led| led != 0).collect();
    leds.dedup();
    leds
}

/// Rows and columns of the picture a device takes: a keyboard's own, or one row with the lamps of
/// all regions. (0, 0): not known.
fn picture_size(reply: &[u8]) -> (u8, u8) {
    let regions = || reply.as_chunks::<5>().0.iter().take_while(|record| record[0] != 0);
    let (rows, columns) = match regions().max_by_key(|record| record[3]) {
        Some(record) if record[3] > 1 => (u32::from(record[3]), u32::from(record[4])),
        _ => (1, regions().map(|record| u32::from(record[4])).sum()),
    };
    if (1..=12).contains(&rows) && (1..=MAX_COLUMNS).contains(&columns) { (rows as u8, columns as u8) } else { (0, 0) }
}

/// What fits into one command.
const MAX_COLUMNS: u32 = 25;

/// The colours of one row, from its first lamp.
fn row_args(row: u8, colours: &[[u8; 3]]) -> Vec<u8> {
    [SAVED_NOT, 0, row, 0, colours.len() as u8 - 1].into_iter().chain(colours.iter().flatten().copied()).collect()
}

/// Shows the rows sent.
const SHOW_ROWS: [u8; 12] = [SAVED_NOT, 0, CUSTOM, 0, 0, 0, 0, 0, 0, 0, 0, 0];

/// Like `allowed`, for pictures: single colours in volatile memory, and showing them.
fn allowed_in_picture(id: u8, args: &[u8]) -> bool {
    match id {
        0x02 => args == SHOW_ROWS,
        0x03 => {
            args.len() > 5
                && args.len() <= 80
                && args[..2] == [SAVED_NOT, 0]
                && args[3] == 0
                && args.len() == 5 + 3 * (usize::from(args[4]) + 1)
        }
        _ => false,
    }
}

const BLACKWIDOW_V4_PRO: u16 = 0x028D;

/// Where a lamp of the picture is on the desk.
fn lamp(pid: u16, kind: Kind, (rows, columns): (u8, u8), row: u8, column: u8) -> Lamp {
    let (left, width) = scenes::place(kind);
    let along = |i: u8, count: u8| (f64::from(i) + 0.5) / f64::from(count.max(1));
    let (x, y) = match (pid, row, column) {
        // Its glow left and right, from the back to the front, and the wrist rest (OpenRGB's map).
        (BLACKWIDOW_V4_PRO, 6, 0..=8) => (0.0, 0.5 * along(column, 9)),
        (BLACKWIDOW_V4_PRO, 6, 9..=17) => (1.0, 0.5 * along(column - 9, 9)),
        (BLACKWIDOW_V4_PRO, 7, _) => (along(column.min(19), 20), 0.5),
        (BLACKWIDOW_V4_PRO, ..) => (along(column, 23).min(1.0), 0.08 * f64::from(row)),
        _ if rows > 1 => (along(column, columns), 0.5 * f64::from(row) / f64::from(rows - 1)),
        _ => (along(column, columns), scenes::MIDDLE),
    };
    let key = if rows > 4 { key(pid, row, column) } else { 0 };
    Lamp { key, ..Lamp::at(left + width * x, y) }
}

/// The key over a lamp of a keyboard's picture; 0: none.
fn key(pid: u16, row: u8, column: u8) -> u8 {
    let Some(first) = first_key(pid) else { return 0 };
    match (pid, row, column) {
        // The space bar and the keys after it are one column further left, then comes a logo.
        (0x0228 | 0x0241 | 0x024E, 5, 6..=11) => keys::at(row, column + 1, first) * u8::from(column < 11),
        // So are the last two of the number pad.
        (0x02A6, 5, 17..) => keys::at(row, column + 1, first),
        _ => keys::at(row, column, first),
    }
}

/// The column of Esc on keyboards whose keys are laid out like all others (OpenRGB's maps); the
/// columns before it hold macro keys. None: another layout, a small one or not known.
fn first_key(pid: u16) -> Option<u8> {
    match pid {
        0x0287 | BLACKWIDOW_V4_PRO => Some(2),
        0x0203 | 0x0209 | 0x0216 | 0x021A | 0x021E | 0x0221 | 0x0226 | 0x0227 | 0x0228 | 0x022A | 0x0241 | 0x0243 | 0x024E | 0x025D
        | 0x025E | 0x0266 | 0x0293 | 0x02A6 | 0x02A7 | 0x0A24 => Some(1),
        0x025A | 0x025C | 0x026B | 0x026C | 0x0290 | 0x0292 | 0x0296 | 0x0298 => Some(0),
        _ => None,
    }
}

/// How often a sleeping device is noticed, and its brightness sent once more.
const LOOK_AFTER: Duration = Duration::from_secs(3);

struct Picture {
    device: HidDev,
    tid: u8,
    leds: Vec<u8>,
    columns: usize,
    lamps: Vec<Lamp>,
    /// The brightness last taken, and when.
    level: Option<(u8, Instant)>,
}

impl Painter for Picture {
    fn lamps(&self) -> &[Lamp] {
        &self.lamps
    }

    fn pace(&self) -> Duration {
        // A mouse gets its pictures by radio, and has few lamps.
        Duration::from_millis(if self.lamps.len() > self.columns && self.tid != WIRELESS_KEYBOARDS { 45 } else { 80 })
    }

    fn paint(&mut self, colours: &[[u8; 3]], look: &Look) -> Shown {
        let level = look.level(255);
        if self.level.is_none_or(|(sent, at)| sent != level || at.elapsed() > LOOK_AFTER) {
            for &led in &self.leds {
                match ask(&self.device, self.tid, 0x04, 3, &[SAVED_NOT, led, level]).0 {
                    Answer::Ok => {}
                    Answer::Asleep => return Shown::Asleep,
                    Answer::No => return Shown::Failed,
                }
            }
            self.level = Some((level, Instant::now()));
        }
        let mut commands: Vec<(u8, Vec<u8>)> =
            colours.chunks(self.columns).enumerate().map(|(row, colours)| (0x03, row_args(row as u8, colours))).collect();
        commands.push((0x02, SHOW_ROWS.to_vec()));
        // A receiver drops what comes while it still passes something on.
        let pause = match (commands.len(), self.tid) {
            (3.., WIRELESS_KEYBOARDS) => 5,
            (3.., _) => 1,
            _ => 8,
        };
        let safe = commands.iter().all(|(id, args)| allowed_in_picture(*id, args));
        if safe && razer::lighting_stream(&self.device, self.tid, &commands, pause) { Shown::Yes } else { Shown::Failed }
    }
}

fn open(target: &Target) -> Option<Box<dyn Painter>> {
    let &[tid, rows, columns, ref leds @ ..] = &target.data[..] else { return None };
    if rows == 0 || columns == 0 {
        return None;
    }
    let device = HidDev::open_feature_only(&target.coll)?;
    let lamps = (0..rows)
        .flat_map(|row| (0..columns).map(move |column| lamp(target.coll.pid, target.kind, (rows, columns), row, column)))
        .collect();
    Some(Box::new(Picture { device, tid, leds: leds.to_vec(), columns: usize::from(columns), lamps, level: None }))
}

fn effect_args(led: u8, look: &Look) -> Vec<u8> {
    let [r, g, b] = look.rgb();
    match look.effect {
        Effect::Breathing => vec![SAVED_NOT, led, 2, 1, 0, 1, r, g, b],
        Effect::Rainbow => vec![SAVED_NOT, led, 3, 0, 0, 0],
        _ => vec![SAVED_NOT, led, 1, 0, 0, 1, r, g, b],
    }
}

fn find(colls: &[HidColl]) -> Vec<Target> {
    let mut found: Vec<Target> = Vec::new();
    for c in colls.iter().filter(|c| c.vid == VID && c.feat_len() == 91) {
        let Some(tid) = transaction_id(c.pid) else { continue };
        let Some(d) = HidDev::open_feature_only(c) else { continue };
        let name = razer::clean_name(hid::product_string(c));
        let key = key_of(VID, &name);
        if found.iter().any(|target| target.key == key) {
            continue;
        }
        let (answer, reply) = ask(&d, tid, 0x80, 0x50, &[0]);
        let leds = regions(&reply);
        if answer != Answer::Ok || leds.is_empty() || leds.len() > 16 {
            continue;
        }
        // Every region has to know an effect for it to be offered.
        let known: Vec<Vec<u8>> =
            leds.iter().map(|&led| ask(&d, tid, 0x81, 0x50, &[led]).1.into_iter().skip(1).take(32).collect()).collect();
        let mut effects = vec![Effect::Solid];
        effects.extend(
            [(2, Effect::Breathing), (3, Effect::Rainbow)]
                .into_iter()
                .filter(|(id, _)| known.iter().all(|effects| effects.contains(id)))
                .map(|(_, effect)| effect),
        );
        // Single colours: only with a picture whose size is known.
        let size = if known.iter().all(|effects| effects.contains(&CUSTOM)) { picture_size(&reply) } else { (0, 0) };
        if size != (0, 0) {
            effects.extend(Effect::DRAWN);
            effects.extend(first_key(c.pid).filter(|_| size.0 > 4).map(|_| Effect::Keys));
        }
        // Its own brightness, to come back to after off.
        let (answer, reply) = ask(&d, tid, 0x84, 3, &[SAVED_NOT, leds[0], 0]);
        let level = reply.get(2).filter(|&&level| answer == Answer::Ok && level > 0).map(|&level| percent(level));
        let mut data = vec![tid, size.0, size.1];
        data.extend(leds);
        let kind = Kind::Device(razer::kind(colls, VID, c.pid, &name));
        found.push(Target { key, name, kind, effects, coll: c.clone(), data, current: None, level });
    }
    found
}

fn show(target: &Target, look: &Look, _settled: bool) -> Shown {
    let Some(d) = HidDev::open_feature_only(&target.coll) else { return Shown::Failed };
    let (tid, leds) = (target.data[0], &target.data[3..]);
    let mut shown = Shown::Yes;
    // Silent commands take a third of a second each: a few are enough.
    let end = Deadline::in_ms(600);
    for &led in leds {
        let mut send = |id: u8, args: &[u8]| match ask(&d, tid, id, args.len() as u8, args).0 {
            Answer::Ok => true,
            Answer::Asleep => {
                shown = Shown::Asleep;
                false
            }
            Answer::No => {
                shown = Shown::Failed;
                !end.passed()
            }
        };
        if look.on && look.effect != Effect::Device && !send(0x02, &effect_args(led, look)) {
            return shown;
        }
        if !send(0x04, &[SAVED_NOT, led, look.level(255)]) {
            return shown;
        }
    }
    shown
}

fn holds(target: &Target) -> bool {
    let Some(d) = HidDev::open_feature_only(&target.coll) else { return true };
    match ask(&d, target.data[0], 0x82, 0x0C, &[SAVED_NOT, target.data[3]]) {
        (Answer::Ok, reply) => reply[2] != CUSTOM,
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::DeviceKind;

    const RED: Look = Look { on: true, effect: Effect::Solid, color: 0x0000_00FF, brightness: 100, speed: 100, tinted: false };

    #[test]
    fn keys_of_the_bottom_row() {
        // Space, right Alt.
        let of = |pid: u16| [6, 7, 8, 10, 11, 12].map(|column| key(pid, 5, column));
        assert_eq!(of(0x0221), [0, 0x2C, 0, 0, 0xE6, 0xE7]);
        assert_eq!(of(0x024E), [0x2C, 0, 0, 0xE6, 0, 0xE7]);
        assert_eq!(key(BLACKWIDOW_V4_PRO, 5, 8), 0x2C);
        assert_eq!([18, 19].map(|column| key(0x02A6, 5, column)), [0x62, 0x63]);
        assert_eq!(key(0x00AB, 0, 0), 0);
    }

    #[test]
    fn regions_of_both_checked_devices() {
        let mut mouse = vec![0x01, 0x19, 0x03, 0x01, 0x01, 0x04, 0x19, 0x03, 0x01, 0x01, 0x0A, 0x19, 0x03, 0x01, 0x0B];
        mouse.resize(80, 0);
        assert_eq!(regions(&mouse), [0x01, 0x04, 0x0A]);
        let mut keyboard = vec![0x05, 0x19, 0x03, 0x09, 0x18];
        keyboard.resize(80, 0);
        assert_eq!(regions(&keyboard), [0x05]);
        assert!(regions(&[0; 80]).is_empty());
        assert_eq!((picture_size(&mouse), picture_size(&keyboard), picture_size(&[0; 80])), ((1, 13), (9, 24), (0, 0)));
    }

    #[test]
    fn levels_in_percent() {
        assert_eq!([0x01, 0x03, 0x66, 0x80, 0xFF].map(percent), [1, 1, 40, 50, 100]);
        for level in 1..=100 {
            assert_eq!(percent(Look { brightness: level, ..RED }.level(255)), level);
        }
    }

    #[test]
    fn looks_as_effects() {
        assert_eq!(effect_args(5, &RED), [0, 5, 1, 0, 0, 1, 0xFF, 0, 0]);
        assert_eq!(effect_args(1, &Look { effect: Effect::Breathing, color: 0x0056_3412, ..RED }), [0, 1, 2, 1, 0, 1, 0x12, 0x34, 0x56]);
        assert_eq!(effect_args(5, &Look { effect: Effect::Rainbow, ..RED }), [0, 5, 3, 0, 0, 0]);
    }

    #[test]
    fn only_safe_commands_pass() {
        for effect in [Effect::Solid, Effect::Breathing, Effect::Rainbow, Effect::Device] {
            let args = effect_args(5, &Look { effect, ..RED });
            assert!(allowed(0x02, args.len() as u8, &args));
        }
        assert!(allowed(0x04, 3, &[0, 5, 0]));
        // The saved slot, "none", streaming, another class's commands, a wrong size.
        assert!(!allowed(0x02, 9, &[1, 5, 1, 0, 0, 1, 0xFF, 0, 0]));
        assert!(!allowed(0x04, 3, &[1, 5, 0]));
        assert!(!allowed(0x02, 6, &[0, 5, 0, 0, 0, 0]));
        assert!(!allowed(0x02, 12, &[0, 0, 8, 0, 0, 0, 0, 0, 0, 0, 0, 0]));
        assert!(!allowed(0x03, 5, &[0; 5]));
        assert!(!allowed(0x02, 6, &[0, 5, 1, 0, 0, 1, 0xFF, 0, 0]));
    }

    #[test]
    fn pictures_are_volatile_and_fit() {
        let row = row_args(5, &[[1, 2, 3]; 24]);
        assert_eq!((row.len(), &row[..8]), (77, &[0, 0, 5, 0, 23, 1, 2, 3][..]));
        assert!(allowed_in_picture(0x03, &row) && allowed_in_picture(0x03, &row_args(0, &[[0; 3]; MAX_COLUMNS as usize])));
        assert!(allowed_in_picture(0x02, &SHOW_ROWS));
        // The saved slot, another effect, a row cut short, any other command.
        let mut saved = row.clone();
        saved[0] = 1;
        assert!(!allowed_in_picture(0x03, &saved) && !allowed_in_picture(0x03, &row[..76]));
        assert!(!allowed_in_picture(0x02, &effect_args(5, &RED)) && !allowed_in_picture(0x04, &[0, 5, 0]));
    }

    #[test]
    fn lamps_lie_on_their_device() {
        let (keyboard, mouse) = (Kind::Device(DeviceKind::Keyboard), Kind::Device(DeviceKind::Mouse));
        for row in 0..9 {
            for column in 0..24 {
                for pid in [BLACKWIDOW_V4_PRO, 0x0258] {
                    let place = lamp(pid, keyboard, (9, 24), row, column);
                    assert!((0.0..=1.0).contains(&place.x) && (0.0..=0.7).contains(&place.y), "{pid:X} {row} {column} {place:?}");
                }
            }
        }
        assert!((0..13).all(|i| (1.15..1.3).contains(&lamp(0x00AB, mouse, (1, 13), 0, i).x)));
    }

    #[test]
    fn products_are_listed_once() {
        let mut all: Vec<u16> = [TID_1F, TID_3F, TID_9F].concat();
        let count = all.len();
        all.sort_unstable();
        all.dedup();
        assert_eq!((count, all.len()), (89, 89));
        assert_eq!((transaction_id(0x028D), transaction_id(0x00AB), transaction_id(0x0532)), (Some(0x1F), Some(0x1F), None));
    }
}
