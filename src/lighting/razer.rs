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
//!
//! args[0] = 00 is the volatile slot. The saved one (01) is never written, and neither is effect 00
//! ("none"): after it a Basilisk V3 was missing from Windows until it was plugged in again
//! (github.com/openrazer/openrazer/pull/2156). Off is brightness 0.
//!
//! Facts from OpenRazer (GPL-2.0+, driver/razerchromacommon.c) and OpenRGB (GPL-2.0+,
//! RazerController.cpp); implemented here from those facts. Checked on a BlackWidow V4 Pro and a
//! Basilisk V3 Pro on its receiver.
use super::{Driver, Effect, Kind, Look, Shown, Target, key_of};
use crate::drivers::razer::{self, Answer};
use crate::hid::{self, HidColl, HidDev};
use crate::util::Deadline;

pub(super) const DRIVER: Driver =
    Driver { find, show, holds, again: Some(|target, look| show(target, look, true)), blind: |_| false, dims: |_| true };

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
const TID_9F: &[u16] = &[0x0271, 0x02D2, 0x02D5, 0x0290, 0x0296];

fn transaction_id(pid: u16) -> Option<u8> {
    [(TID_1F, 0x1F), (TID_3F, 0x3F), (TID_9F, 0x9F)].into_iter().find(|(pids, _)| pids.contains(&pid)).map(|(_, tid)| tid)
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
        // Its own brightness, to come back to after off.
        let (answer, reply) = ask(&d, tid, 0x84, 3, &[SAVED_NOT, leds[0], 0]);
        let level = reply.get(2).filter(|&&level| answer == Answer::Ok && level > 0).map(|&level| percent(level));
        let mut data = vec![tid];
        data.extend(leds);
        let kind = Kind::Device(razer::kind(colls, VID, c.pid, &name));
        found.push(Target { key, name, kind, effects, coll: c.clone(), data, current: None, level });
    }
    found
}

fn show(target: &Target, look: &Look, _settled: bool) -> Shown {
    let Some(d) = HidDev::open_feature_only(&target.coll) else { return Shown::Failed };
    let (tid, leds) = (target.data[0], &target.data[1..]);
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
    match ask(&d, target.data[0], 0x82, 0x0C, &[SAVED_NOT, target.data[1]]) {
        (Answer::Ok, reply) => reply[2] != CUSTOM,
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Look = Look { on: true, effect: Effect::Solid, color: 0x0000_00FF, brightness: 100 };

    #[test]
    fn regions_of_both_checked_devices() {
        let mut mouse = vec![0x01, 0x19, 0x03, 0x01, 0x01, 0x04, 0x19, 0x03, 0x01, 0x01, 0x0A, 0x19, 0x03, 0x01, 0x0B];
        mouse.resize(80, 0);
        assert_eq!(regions(&mouse), [0x01, 0x04, 0x0A]);
        let mut keyboard = vec![0x05, 0x19, 0x03, 0x09, 0x18];
        keyboard.resize(80, 0);
        assert_eq!(regions(&keyboard), [0x05]);
        assert!(regions(&[0; 80]).is_empty());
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
    fn products_are_listed_once() {
        let mut all: Vec<u16> = [TID_1F, TID_3F, TID_9F].concat();
        let count = all.len();
        all.sort_unstable();
        all.dedup();
        assert_eq!((count, all.len()), (89, 89));
        assert_eq!((transaction_id(0x028D), transaction_id(0x00AB), transaction_id(0x0532)), (Some(0x1F), Some(0x1F), None));
    }
}
