//! SteelSeries lights (VID 1038): mice, QcK Prism mousepads and Apex keyboards.
//!
//! No report has an id, so each starts with 00, left out below. `z` is a zone, `l` a brightness.
//!
//!   Aerox 3/5 wired, Rival 3 Gen 2    21 mask RGB*3 (the bytes of zones not in the mask are 00)
//!                                     22 07 rainbow, 23 l (0-64h)
//!   Aerox and Prime wireless          21 01 z RGB on the cable; 61 01 z RGB through the receiver,
//!                                     which answers each command; 40 FF = it cannot reach the mouse
//!   Prime Mini                        21 00 RGB
//!   Rival 5                           21 FF 03 RGB*10, 22 FF 03 rainbow
//!   Rival 100/105/106/110/300S        07 00 effect (1 steady, 3 breathing), 05 00 RGB
//!   Rival 300                         07 z effect, 08 z RGB
//!   Rival 3                           06 00 effect (4 steady, 2 breathing, 0 rainbow), 05 00 z RGB l
//!   Prime, Prime+                     62 01 RGB, 15 zeros, FF
//!   Rival 310, Sensei 310 / TEN       5B: a colour cycle, see `Cycle`
//!   Rival 600                         05: the same with other offsets, as a feature report
//!   QcK Prism (2 lights)              feature 0E: the colours; output 0D: show them
//!   Apex 3                            0A 00 l (0-64h), 0B 00 RGB*10
//!   Apex 3 TKL                        23 l (0-10h), 21 FF RGB*8, 22 FF rainbow
//!   Apex 5, 7, 9, Pro                 feature 3A / 40 / 61, count, then (HID usage, RGB) per key;
//!                                     feature 4B first on the newest; output 3B / 41 gives the
//!                                     keyboard back to its own lighting
//!   read only                         90, 10 firmware; 92, D2 battery; A3 brightness
//!
//! The sources save with a command of its own or know none, so all of this should be lost without
//! power. Only the Rival 5 may save each change by itself (OpenRGB): it is written only once a
//! change is final. The same number can mean different things: 61 is DPI on a Prime and a colour
//! behind a receiver, 23 is brightness on a wired Aerox and the dim timer on a wireless one.
//! `allowed` therefore knows the whole packets of each group. Saving (09, 11, 51, 59, 06 00 08),
//! DPI and polling rate are in none of them.
//!
//! Facts from rivalcfg (WTFPL), OpenRGB (GPL-2.0-or-later, SteelSeriesController), libratbag (MIT,
//! driver-steelseries.c) and the SignalRGB plugins (no licence file); implemented here from those
//! facts, nothing copied. Not tested on hardware.
use super::{Driver, Effect, Kind, Look, Shown, Target, key_of};
use crate::device::DeviceKind;
use crate::hid::{self, HidColl, HidDev};
use crate::util::{Deadline, sleep_ms};

pub(super) const DRIVER: Driver = Driver {
    find: find_volatile,
    show,
    holds: |_| true,
    again: Some(|target, look| show(target, look, true)),
    blind: |target| matches!(group_of(target), Some(Apex(Gen::Air))),
    dims: |target| matches!(group_of(target), Some(Apex3 | Apex3Tkl)),
    open: None,
};
/// Not shown again after a power loss: that would be one more write to its memory.
pub(super) const RIVAL_5: Driver =
    Driver { find: find_rival_5, show, holds: |_| true, again: None, blind: |_| false, dims: |_| false, open: None };

const VID: u16 = 0x1038;
/// Old mice hang when commands come faster (rivalcfg).
const PAUSE_MS: u64 = 50;
/// For all replies of a receiver to one look: a silent one must not hold up the other lights.
const REPLIES_MS: u64 = 250;
/// What a receiver answers when it cannot reach its mouse.
const UNREACHABLE: [u8; 2] = [0x40, 0xFF];

/// Models that take the same packets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Group {
    /// Aerox 3 and 5 without a radio, Rival 3 Gen 2.
    Wired,
    /// A wireless mouse on its cable, with this many zones.
    Cable(u8),
    /// The same mouse through its receiver.
    Air(u8),
    PrimeMini,
    Rival5,
    Rival100,
    /// Lit like the Rival 100, but without a known way to ask for the firmware.
    Rival110,
    Rival300,
    Rival3,
    Prime,
    Rival310,
    Rival600,
    Qck,
    Apex3,
    Apex3Tkl,
    Apex(Gen),
}

/// The generations of the Apex keyboards with a light per key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Gen {
    One,
    Two,
    Three,
    /// The third one, wireless.
    Air,
}

use Group::{
    Air, Apex, Apex3, Apex3Tkl, Cable, Prime, PrimeMini, Qck, Rival3, Rival5, Rival100, Rival110, Rival300, Rival310, Rival600, Wired,
};

const MODELS: &[(u16, Group, &str)] = &[
    (0x1836, Wired, "SteelSeries Aerox 3"),
    (0x1850, Wired, "SteelSeries Aerox 5"),
    (0x1870, Wired, "SteelSeries Rival 3 Gen 2"),
    (0x183A, Cable(3), "SteelSeries Aerox 3 Wireless"),
    (0x1838, Air(3), "SteelSeries Aerox 3 Wireless"),
    (0x187A, Cable(3), "SteelSeries Aerox 3 Wireless CS2 Dragon Lore Edition"),
    (0x1878, Air(3), "SteelSeries Aerox 3 Wireless CS2 Dragon Lore Edition"),
    (0x1890, Air(3), "SteelSeries Aerox 3 Wireless Gen 2"),
    (0x1854, Cable(3), "SteelSeries Aerox 5 Wireless"),
    (0x1852, Air(3), "SteelSeries Aerox 5 Wireless"),
    (0x185E, Cable(3), "SteelSeries Aerox 5 Wireless Destiny 2 Edition"),
    (0x185C, Air(3), "SteelSeries Aerox 5 Wireless Destiny 2 Edition"),
    (0x1862, Cable(3), "SteelSeries Aerox 5 Wireless Diablo IV Edition"),
    (0x1860, Air(3), "SteelSeries Aerox 5 Wireless Diablo IV Edition"),
    (0x185A, Cable(3), "SteelSeries Aerox 9 Wireless"),
    (0x1858, Air(3), "SteelSeries Aerox 9 Wireless"),
    (0x1876, Cable(3), "SteelSeries Aerox 9 Wireless WoW Edition"),
    (0x1874, Air(3), "SteelSeries Aerox 9 Wireless WoW Edition"),
    (0x1842, Cable(1), "SteelSeries Prime Wireless"),
    (0x1840, Air(1), "SteelSeries Prime Wireless"),
    (0x184A, Cable(1), "SteelSeries Prime Mini Wireless"),
    (0x1848, Air(1), "SteelSeries Prime Mini Wireless"),
    (0x184D, PrimeMini, "SteelSeries Prime Mini"),
    (0x183C, Rival5, "SteelSeries Rival 5"),
    (0x183E, Rival5, "SteelSeries Rival 5 Destiny 2 Edition"),
    (0x1702, Rival100, "SteelSeries Rival 100"),
    (0x170A, Rival100, "SteelSeries Rival 100 (Dell)"),
    (0x170B, Rival100, "SteelSeries Rival 100 Dota 2 Edition"),
    (0x170C, Rival100, "SteelSeries Rival 100 Dota 2 Edition (Lenovo)"),
    (0x1814, Rival100, "SteelSeries Rival 105"),
    (0x1816, Rival110, "SteelSeries Rival 106"),
    (0x1729, Rival110, "SteelSeries Rival 110"),
    (0x1810, Rival110, "SteelSeries Rival 300S"),
    (0x1384, Rival300, "SteelSeries Rival"),
    (0x1392, Rival300, "SteelSeries Rival Dota 2 Edition"),
    (0x1710, Rival300, "SteelSeries Rival 300"),
    (0x1712, Rival300, "SteelSeries Rival 300 Fallout 4 Edition"),
    (0x171C, Rival300, "SteelSeries Rival 300 Evil Geniuses Edition"),
    (0x1394, Rival300, "SteelSeries Rival 300 CS:GO Fade Edition"),
    (0x1716, Rival300, "SteelSeries Rival 300 CS:GO Fade Edition"),
    (0x171A, Rival300, "SteelSeries Rival 300 CS:GO Hyper Beast Edition"),
    (0x1714, Rival300, "SteelSeries Rival 300 Acer Predator Edition"),
    (0x1718, Rival300, "SteelSeries Rival 300 HP Omen Edition"),
    (0x1824, Rival3, "SteelSeries Rival 3"),
    (0x184C, Rival3, "SteelSeries Rival 3"),
    (0x182E, Prime, "SteelSeries Prime"),
    (0x182A, Prime, "SteelSeries Prime Rainbow Six Siege Edition"),
    (0x1856, Prime, "SteelSeries Prime CS:GO Neo Noir Edition"),
    (0x182C, Prime, "SteelSeries Prime+"),
    (0x1720, Rival310, "SteelSeries Rival 310"),
    (0x171E, Rival310, "SteelSeries Rival 310 CS:GO Howl Edition"),
    (0x1736, Rival310, "SteelSeries Rival 310 PUBG Edition"),
    (0x1722, Rival310, "SteelSeries Sensei 310"),
    (0x1832, Rival310, "SteelSeries Sensei TEN"),
    (0x1834, Rival310, "SteelSeries Sensei TEN CS:GO Neon Rider Edition"),
    (0x1724, Rival600, "SteelSeries Rival 600"),
    (0x172E, Rival600, "SteelSeries Rival 600 Dota 2 Edition"),
    (0x150A, Qck, "SteelSeries QcK Prism Cloth Medium"),
    (0x150D, Qck, "SteelSeries QcK Prism Cloth XL"),
    (0x151E, Qck, "SteelSeries QcK Prism Cloth XL Destiny Edition"),
    (0x1520, Qck, "SteelSeries QcK Prism Cloth XL Destiny 2 Lightfall Edition"),
    (0x1516, Qck, "SteelSeries QcK Prism Cloth 3XL"),
    (0x1518, Qck, "SteelSeries QcK Prism Cloth 4XL"),
    (0x151A, Qck, "SteelSeries QcK Prism Cloth 5XL"),
    (0x161A, Apex3, "SteelSeries Apex 3"),
    (0x1622, Apex3Tkl, "SteelSeries Apex 3 TKL"),
    (0x161C, Apex(Gen::One), "SteelSeries Apex 5"),
    (0x1612, Apex(Gen::One), "SteelSeries Apex 7"),
    (0x1618, Apex(Gen::One), "SteelSeries Apex 7 TKL"),
    (0x1610, Apex(Gen::One), "SteelSeries Apex Pro"),
    (0x1614, Apex(Gen::One), "SteelSeries Apex Pro TKL"),
    (0x1634, Apex(Gen::Two), "SteelSeries Apex 9 TKL"),
    (0x1620, Apex(Gen::Two), "SteelSeries Apex 9 Mini"),
    (0x1628, Apex(Gen::Two), "SteelSeries Apex Pro TKL 2023"),
    (0x1642, Apex(Gen::Three), "SteelSeries Apex Pro TKL Gen 3"),
    (0x1630, Apex(Gen::Air), "SteelSeries Apex Pro TKL Wireless 2023"),
    (0x1632, Apex(Gen::Air), "SteelSeries Apex Pro TKL Wireless 2023"),
    (0x1644, Apex(Gen::Air), "SteelSeries Apex Pro TKL Wireless Gen 3"),
    (0x1646, Apex(Gen::Air), "SteelSeries Apex Pro TKL Wireless Gen 3"),
];

/// Keyboards that take the packets of the third generation from firmware 1.19.7 on.
const UPDATED: [u16; 3] = [0x1614, 0x1634, 0x1620];
const UPDATED_FROM: (u32, u32, u32) = (1, 19, 7);

fn model(pid: u16) -> Option<(Group, &'static str)> {
    MODELS.iter().find(|(p, ..)| *p == pid).map(|&(_, group, name)| (group, name))
}

// ---- packets -----------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Report {
    Output,
    Feature,
    /// A feature report where the collection has them, else an output report: the sources
    /// disagree, and the collection tells which one it takes.
    Either,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Packet {
    report: Report,
    /// With the leading 00.
    bytes: Vec<u8>,
}

impl Packet {
    fn new(report: Report, payload: &[u8]) -> Self {
        Self { report, bytes: [&[0], payload].concat() }
    }

    fn output(payload: &[u8]) -> Self {
        Self::new(Report::Output, payload)
    }

    fn feature(payload: &[u8]) -> Self {
        Self::new(Report::Feature, payload)
    }

    fn report_on(&self, c: &HidColl) -> Report {
        match self.report {
            Report::Either if usize::from(c.feat_len()) >= self.bytes.len() => Report::Feature,
            Report::Either => Report::Output,
            known => known,
        }
    }

    fn fits(&self, c: &HidColl) -> bool {
        let len = if self.report_on(c) == Report::Feature { c.feat_len() } else { c.out_len() };
        self.bytes.len() <= usize::from(len)
    }
}

/// Where the parts of a colour cycle are, counted from the command byte. The colours follow the
/// header: the first one alone, then each with its distance from the one before (FF = a whole turn).
struct Cycle {
    command: u8,
    zones: u8,
    zone_again: Option<usize>,
    /// Milliseconds, little endian.
    duration: usize,
    /// 01: stop at the end, which is how one colour is shown.
    once: usize,
    count: usize,
    colors: usize,
}

const CYCLE_310: Cycle = Cycle { command: 0x5B, zones: 2, zone_again: None, duration: 0x03, once: 0x13, count: 0x1B, colors: 0x1C };
const CYCLE_600: Cycle = Cycle { command: 0x05, zones: 8, zone_again: Some(0x07), duration: 0x08, once: 0x18, count: 0x1D, colors: 0x1E };

impl Cycle {
    fn payload(&self, zone: u8, look: &Look) -> Vec<u8> {
        let color = look.dimmed();
        let level = look.level(255);
        let (ms, stops): (u16, Vec<([u8; 3], u8)>) = match look.effect {
            Effect::Breathing if look.on => (5000, vec![([0; 3], 0), (color, 0x7F), ([0; 3], 0x7F)]),
            Effect::Rainbow if look.on => {
                (10_000, vec![([level, 0, 0], 0), ([0, level, 0], 0x55), ([0, 0, level], 0x55), ([level, 0, 0], 0x55)])
            }
            _ => (1000, vec![(color, 0)]),
        };
        let mut p = vec![0; self.colors];
        p[0] = self.command;
        p[2] = zone;
        if let Some(again) = self.zone_again {
            p[again] = zone;
        }
        p[self.duration..self.duration + 2].copy_from_slice(&ms.to_le_bytes());
        p[self.once] = u8::from(stops.len() == 1);
        p[self.count] = stops.len() as u8;
        p.extend(stops[0].0);
        for (rgb, distance) in stops {
            p.extend(rgb);
            p.push(distance);
        }
        p
    }

    fn uses(&self, at: usize) -> bool {
        [2, self.duration, self.duration + 1, self.once, self.count].contains(&at) || self.zone_again == Some(at)
    }

    fn allows(&self, p: &[u8]) -> bool {
        p.len() > self.colors
            && p[0] == self.command
            && p[2] < self.zones
            && p[self.once] <= 1
            && self.zone_again.is_none_or(|again| p[again] == p[2])
            && (1..=4).contains(&p[self.count])
            && p.len() == self.colors + 3 + 4 * usize::from(p[self.count])
            // Among the rest is the mask of the buttons that would start the cycle.
            && (1..self.colors).all(|at| p[at] == 0 || self.uses(at))
    }
}

/// Both lights of a QcK Prism. The constants are the same in both sources and unexplained there.
fn qck_payload([r, g, b]: [u8; 3]) -> Vec<u8> {
    let mut p = vec![0; 28];
    (p[0x00], p[0x02]) = (0x0E, 2);
    for at in [0x04, 0x10] {
        p[at..at + 6].copy_from_slice(&[r, g, b, 0xFF, 0x32, 0xC8]);
    }
    for at in [0x0D, 0x18, 0x19, 0x1B] {
        p[at] = 1;
    }
    p
}

/// The HID usages of every key that can have a light, with the Fn and the logo codes. A keyboard
/// ignores those it does not have.
fn keys() -> Vec<u8> {
    (0x04..=0x64).chain(0x87..=0x8B).chain(0xE0..=0xE7).chain([0xF0, 0xFB]).collect()
}

fn keys_payload(command: u8, keys: &[u8], [r, g, b]: [u8; 3]) -> Vec<u8> {
    [command, keys.len() as u8].into_iter().chain(keys.iter().flat_map(|&key| [key, r, g, b])).collect()
}

fn keys_command(generation: Gen) -> u8 {
    match generation {
        Gen::One => 0x3A,
        Gen::Two | Gen::Three => 0x40,
        Gen::Air => 0x61,
    }
}

fn release_command(generation: Gen) -> u8 {
    match generation {
        Gen::One | Gen::Two => 0x3B,
        Gen::Three | Gen::Air => 0x41,
    }
}

/// What to send for a look: no colour for the device's own lighting.
fn packets(group: Group, look: &Look) -> Vec<Packet> {
    if look.on && look.effect == Effect::Device {
        return match group {
            // Only undoes the brightness 0 of "off".
            Apex3 => vec![Packet::output(&[0x0A, 0x00, look.level(0x64)])],
            Apex3Tkl => vec![Packet::output(&[0x23, look.level(0x10)])],
            Apex(generation) => vec![Packet::output(&[release_command(generation)])],
            _ => Vec::new(),
        };
    }
    let rainbow = look.on && look.effect == Effect::Rainbow;
    let breathing = look.on && look.effect == Effect::Breathing;
    // Black while off; without the brightness for devices that have one of their own.
    let full = if look.on { look.rgb() } else { [0; 3] };
    let [r, g, b] = look.dimmed();
    match group {
        Wired => {
            let level = Packet::output(&[0x23, look.level(0x64)]);
            if rainbow {
                return vec![level, Packet::output(&[0x22, 0x07])];
            }
            let zones = (0..3).map(|zone| Packet::output(&[&[0x21, 1 << zone][..], &vec![0; 3 * zone], &full].concat()));
            look.on.then_some(level).into_iter().chain(zones).collect()
        }
        Cable(zones) => (0..zones).map(|zone| Packet::output(&[0x21, 0x01, zone, r, g, b])).collect(),
        Air(zones) => (0..zones).map(|zone| Packet::output(&[0x61, 0x01, zone, r, g, b])).collect(),
        PrimeMini => vec![Packet::output(&[0x21, 0x00, r, g, b])],
        Rival5 if rainbow => vec![Packet::output(&[0x22, 0xFF, 0x03])],
        Rival5 => vec![Packet::output(&[&[0x21, 0xFF, 0x03][..], &[r, g, b].repeat(10)].concat())],
        Rival100 | Rival110 => {
            vec![Packet::output(&[0x07, 0x00, if breathing { 3 } else { 1 }]), Packet::output(&[0x05, 0x00, r, g, b])]
        }
        Rival300 => [1, 2]
            .into_iter()
            .flat_map(|zone| [Packet::output(&[0x07, zone, if breathing { 3 } else { 1 }]), Packet::output(&[0x08, zone, r, g, b])])
            .collect(),
        Rival3 if rainbow => vec![Packet::output(&[0x06, 0x00, 0x00])],
        Rival3 => {
            let [r, g, b] = full;
            let zones = (1..=4).map(|zone| Packet::output(&[0x05, 0x00, zone, r, g, b, look.level(0x64)]));
            std::iter::once(Packet::output(&[0x06, 0x00, if breathing { 2 } else { 4 }])).chain(zones).collect()
        }
        Prime => vec![Packet::output(&[&[0x62, 0x01, r, g, b][..], &[0; 15], &[0xFF]].concat())],
        Rival310 => (0..CYCLE_310.zones).map(|zone| Packet::new(Report::Either, &CYCLE_310.payload(zone, look))).collect(),
        Rival600 => (0..CYCLE_600.zones).map(|zone| Packet::feature(&CYCLE_600.payload(zone, look))).collect(),
        Qck => vec![Packet::feature(&qck_payload([r, g, b])), Packet::output(&[0x0D])],
        Apex3 if !look.on => vec![Packet::output(&[0x0A, 0x00, 0])],
        Apex3 => vec![Packet::output(&[0x0A, 0x00, look.level(0x64)]), Packet::output(&[&[0x0B, 0x00][..], &full.repeat(10)].concat())],
        Apex3Tkl if !look.on => vec![Packet::output(&[0x23, 0])],
        Apex3Tkl => {
            let colors = if rainbow { [&[0x22, 0xFF][..], &[0; 24]].concat() } else { [&[0x21, 0xFF][..], &full.repeat(8)].concat() };
            vec![Packet::output(&colors), Packet::output(&[0x23, look.level(0x10)])]
        }
        Apex(generation) => {
            let colors = Packet::feature(&keys_payload(keys_command(generation), &keys(), [r, g, b]));
            // Each time: after a sleep or its own lighting the keyboard has forgotten it.
            let start = matches!(generation, Gen::Three | Gen::Air).then(|| Packet::feature(&[0x4B]));
            start.into_iter().chain([colors]).collect()
        }
    }
}

/// The last gate before the device: the whole packets above by group, and nothing else.
fn allowed(group: Group, packet: &Packet) -> bool {
    let Some((0, p)) = packet.bytes.split_first() else { return false };
    if query(group).is_some_and(|query| query == *packet) {
        return true;
    }
    match (group, packet.report, p) {
        (
            Wired,
            Report::Output,
            [0x21, 0x01, _, _, _]
            | [0x21, 0x02, 0, 0, 0, _, _, _]
            | [0x21, 0x04, 0, 0, 0, 0, 0, 0, _, _, _]
            | [0x22, 0x07]
            | [0x23, 0..=0x64],
        ) => true,
        (Cable(zones), Report::Output, [0x21, 0x01, zone, _, _, _]) => *zone < zones,
        (Air(zones), Report::Output, [0x61, 0x01, zone, _, _, _]) => *zone < zones,
        (PrimeMini, Report::Output, [0x21, 0x00, _, _, _]) => true,
        (Rival5, Report::Output, [0x21, 0xFF, 0x03, colors @ ..]) => colors.len() == 30,
        (Rival5, Report::Output, [0x22, 0xFF, 0x03]) => true,
        (Rival100 | Rival110, Report::Output, [0x07, 0x00, 1 | 3] | [0x05, 0x00, _, _, _]) => true,
        (Rival300, Report::Output, [0x07, 1 | 2, 1 | 3] | [0x08, 1 | 2, _, _, _]) => true,
        (Rival3, Report::Output, [0x06, 0x00, 0 | 2 | 4] | [0x05, 0x00, 1..=4, _, _, _, 0..=0x64]) => true,
        (Prime, Report::Output, [0x62, 0x01, _, _, _, zeros @ .., 0xFF]) => *zeros == [0; 15],
        (Rival310, Report::Either, p) => CYCLE_310.allows(p),
        (Rival600, Report::Feature, p) => CYCLE_600.allows(p),
        (Qck, Report::Output, [0x0D]) => true,
        (Qck, Report::Feature, [0x0E, 0x00, 0x02, 0x00, r, g, b, ..]) => *p == qck_payload([*r, *g, *b])[..],
        (Apex3, Report::Output, [0x0A, 0x00, 0..=0x64]) => true,
        (Apex3, Report::Output, [0x0B, 0x00, colors @ ..]) => colors.len() == 30,
        (Apex3Tkl, Report::Output, [0x23, 0..=0x10]) => true,
        (Apex3Tkl, Report::Output, [0x21 | 0x22, 0xFF, colors @ ..]) => colors.len() == 24,
        (Apex(Gen::Three | Gen::Air), Report::Feature, [0x4B]) => true,
        (Apex(generation), Report::Output, [command]) => *command == release_command(generation),
        (Apex(generation), Report::Feature, [command, count, keys @ ..]) => {
            *command == keys_command(generation) && *count > 0 && keys.len() == 4 * usize::from(*count)
        }
        _ => false,
    }
}

// ---- finding -----------------------------------------------------------------------------------

/// The question that shows the device is the one its product id says. None: no source knows one,
/// so that the exact id, interface and report lengths have to do.
fn query(group: Group) -> Option<Packet> {
    Some(match group {
        // OpenRGB asks with a feature report; without those only an output report is left.
        Wired | PrimeMini => Packet::new(Report::Either, &[0x90, 0x00]),
        Rival310 | Apex(Gen::One | Gen::Two | Gen::Three) => Packet::output(&[0x90, 0x00]),
        Rival100 | Rival300 | Rival3 | Rival600 => Packet::output(&[0x10, 0x00]),
        Cable(_) => Packet::output(&[0x92]),
        Air(_) => Packet::output(&[0xD2]),
        Apex3Tkl => Packet::output(&[0xA3]),
        // OpenRGB: a Rival 5 has no such command.
        Rival5 | Rival110 | Prime | Qck | Apex3 | Apex(Gen::Air) => return None,
    })
}

/// The firmware of an Apex: "1.19.7" as text, after the 90 of the question on newer ones.
fn version(reply: &[u8]) -> Option<(u32, u32, u32)> {
    let text: Vec<u8> = reply.strip_prefix(&[0x90]).unwrap_or(reply).iter().copied().filter(|&b| b != 0).collect();
    let mut parts = text.splitn(3, |&b| b == b'.');
    let mut number = |whole: bool| {
        let part = parts.next()?;
        let digits = part.iter().take_while(|b| b.is_ascii_digit()).count();
        if whole && digits != part.len() {
            return None;
        }
        std::str::from_utf8(&part[..digits]).ok()?.parse().ok()
    };
    Some((number(true)?, number(true)?, number(false)?))
}

/// The group to talk to by the reply to `query`; None when it is not a reply to that.
fn identified(pid: u16, group: Group, reply: &[u8]) -> Option<Group> {
    let known = match group {
        Wired | PrimeMini => matches!(reply, [0x90, first, ..] if first.is_ascii_digit()),
        // Two numbers without an echo.
        Rival310 | Rival100 | Rival300 | Rival3 | Rival600 => matches!(reply, [a, b, ..] if !matches!((a, b), (0, 0) | (0xFF, 0xFF))),
        // Zeros: the mouse is off or asleep, and only its receiver answers.
        Cable(_) => matches!(reply, [0x92, rest @ ..] if rest.iter().take(2).any(|&b| b != 0)),
        Air(_) => matches!(reply, [0xD2, rest @ ..] if rest.iter().take(2).any(|&b| b != 0)),
        Apex3Tkl => matches!(reply, [0xA3, 0..=0x10, ..]),
        Apex(_) => {
            let version = version(reply)?;
            return Some(if UPDATED.contains(&pid) && version >= UPDATED_FROM { Apex(Gen::Three) } else { group });
        }
        Rival5 | Rival110 | Prime | Qck | Apex3 => false,
    };
    known.then_some(group)
}

fn effects(group: Group) -> Vec<Effect> {
    match group {
        Wired | Rival5 | Apex3Tkl => vec![Effect::Solid, Effect::Rainbow],
        Rival100 | Rival110 | Rival300 => vec![Effect::Solid, Effect::Breathing],
        Rival3 | Rival310 | Rival600 => vec![Effect::Solid, Effect::Breathing, Effect::Rainbow],
        // The keyboard stays in GearBar's colours until it is given back.
        Apex(_) => vec![Effect::Solid, Effect::Device],
        Cable(_) | Air(_) | PrimeMini | Prime | Qck | Apex3 => vec![Effect::Solid],
    }
}

fn is_apex_length(feature_len: u16) -> bool {
    matches!(feature_len, 513 | 642 | 643)
}

/// Whether this is the collection the group's packets go to.
fn is_its_collection(group: Group, c: &HidColl) -> bool {
    let vendor = c.page() >= 0xFF00;
    let ffc0 = c.page() == 0xFFC0 && c.usage() == 1;
    let place = match group {
        Wired | Cable(_) | Air(_) | PrimeMini => c.iface == 3 && ffc0,
        Rival5 => c.iface == 0 && ffc0,
        Rival100 | Rival110 | Rival300 | Prime | Rival310 | Rival600 => c.iface == 0 && vendor,
        Rival3 => c.iface == 3 && vendor,
        Qck => c.iface == 0 && c.feat_len() == 525 && c.out_len() == 65,
        Apex3 => c.iface == 3 && c.out_len() == 33,
        Apex3Tkl => c.iface == 1 && ffc0 && c.out_len() == 65,
        // The lengths the sources know: a keyboard stalls on any other. They name the usage page of
        // the wireless ones only.
        Apex(Gen::Air) => c.iface == 3 && ffc0 && is_apex_length(c.feat_len()),
        Apex(_) => c.iface == 1 && vendor && c.usage() == 1 && is_apex_length(c.feat_len()),
    };
    let look = |effect| Look { on: true, effect, color: 0, brightness: 100, speed: 100, tinted: false };
    place && effects(group).into_iter().flat_map(|effect| packets(group, &look(effect))).all(|packet| packet.fits(c))
}

fn find_volatile(colls: &[HidColl]) -> Vec<Target> {
    find(colls, |group| group != Rival5)
}

fn find_rival_5(colls: &[HidColl]) -> Vec<Target> {
    find(colls, |group| group == Rival5)
}

fn find(colls: &[HidColl], wanted: fn(Group) -> bool) -> Vec<Target> {
    let mut found: Vec<Target> = Vec::new();
    for c in colls.iter().filter(|c| c.vid == VID) {
        let Some((group, model)) = model(c.pid) else { continue };
        // By model, not by what the device calls itself: a cable and a receiver are one light.
        let key = key_of(VID, model);
        if !wanted(group) || !is_its_collection(group, c) || found.iter().any(|target| target.key == key) {
            continue;
        }
        let Some(group) = HidDev::open(c).and_then(|d| identify(&d, group)) else { continue };
        let name = Some(hid::product_string(c)).filter(|name| !name.is_empty()).unwrap_or_else(|| model.into());
        let kind = Kind::Device(match group {
            Qck => DeviceKind::Other,
            Apex3 | Apex3Tkl | Apex(_) => DeviceKind::Keyboard,
            _ => DeviceKind::Mouse,
        });
        let data = vec![u8::from(group == Apex(Gen::Three))];
        found.push(Target { key, name, kind, effects: effects(group), coll: c.clone(), data, current: None, level: None });
    }
    found
}

fn identify(d: &HidDev, group: Group) -> Option<Group> {
    let Some(query) = query(group) else { return Some(group) };
    // Twice: the maker's program uses the same collection and can take the reply.
    for _ in 0..2 {
        if !send(d, group, &query) {
            return None;
        }
        let end = Deadline::in_ms(300);
        while !end.passed() {
            let Some(reply) = d.read(end.left_ms()) else { break };
            if let Some(group) = identified(d.coll().pid, group, &reply) {
                return Some(group);
            }
            if matches!(group, Air(_)) && reply.starts_with(&UNREACHABLE) {
                return None;
            }
        }
    }
    None
}

// ---- showing -----------------------------------------------------------------------------------

fn send(d: &HidDev, group: Group, packet: &Packet) -> bool {
    if !allowed(group, packet) || !packet.fits(d.coll()) {
        return false;
    }
    d.flush();
    match packet.report_on(d.coll()) {
        Report::Feature => d.set_feature_strict(&packet.bytes),
        _ => d.write_strict(&packet.bytes, 500),
    }
}

/// The group found: the firmware may have moved a keyboard to the third generation.
fn group_of(target: &Target) -> Option<Group> {
    let (group, _) = model(target.coll.pid)?;
    Some(if target.data == [1] { Apex(Gen::Three) } else { group })
}

/// Groups not written while a slider is still being dragged: the Rival 5 may save each write, and
/// the eight packets of a Rival 600 take too long.
fn waits(group: Group) -> bool {
    matches!(group, Rival5 | Rival600)
}

/// Waits for a receiver's reply to a colour; false when it cannot reach the mouse.
fn reached(d: &HidDev, end: &Deadline) -> bool {
    while !end.passed() {
        match d.read(end.left_ms()) {
            Some(reply) if reply.starts_with(&UNREACHABLE) => return false,
            // Other replies are to the battery query, which goes through the same collection.
            Some(reply) if reply.first() != Some(&0x61) => {}
            _ => break,
        }
    }
    true
}

fn show(target: &Target, look: &Look, settled: bool) -> Shown {
    let Some(group) = group_of(target) else { return Shown::Failed };
    let packets = packets(group, look);
    if packets.is_empty() || (waits(group) && !settled) {
        return Shown::Yes;
    }
    let Some(d) = HidDev::open(&target.coll) else { return Shown::Failed };
    let replies = Deadline::in_ms(REPLIES_MS);
    for packet in &packets {
        // No more after a failure: a hung device would take the whole timeout for each.
        if !send(&d, group, packet) {
            return Shown::Failed;
        }
        let pause = Deadline::in_ms(PAUSE_MS);
        if matches!(group, Air(_)) && !reached(&d, &replies) {
            return Shown::Asleep;
        }
        sleep_ms(pause.left_ms().into());
    }
    Shown::Yes
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Look = Look { on: true, effect: Effect::Solid, color: 0x0000_00FF, brightness: 100, speed: 100, tinted: false };
    const OFF: Look = Look { on: false, ..RED };
    const RAINBOW: Look = Look { effect: Effect::Rainbow, ..RED };
    const BREATHING: Look = Look { effect: Effect::Breathing, ..RED };
    const OWN: Look = Look { effect: Effect::Device, ..RED };

    fn bytes(group: Group, look: &Look) -> Vec<Vec<u8>> {
        packets(group, look).into_iter().map(|packet| packet.bytes).collect()
    }

    fn output(payload: &[u8]) -> Packet {
        Packet::output(payload)
    }

    #[test]
    fn modern_mice() {
        assert_eq!(
            bytes(Wired, &RED),
            [
                vec![0, 0x23, 0x64],
                vec![0, 0x21, 1, 0xFF, 0, 0],
                vec![0, 0x21, 2, 0, 0, 0, 0xFF, 0, 0],
                vec![0, 0x21, 4, 0, 0, 0, 0, 0, 0, 0xFF, 0, 0],
            ]
        );
        assert_eq!(bytes(Wired, &RAINBOW), [vec![0, 0x23, 0x64], vec![0, 0x22, 7]]);
        assert_eq!(bytes(Wired, &OFF)[0], [0, 0x21, 1, 0, 0, 0]);
        assert_eq!(bytes(Cable(3), &RED), [0, 1, 2].map(|zone| vec![0, 0x21, 1, zone, 0xFF, 0, 0]));
        assert_eq!(bytes(Air(3), &RED), [0, 1, 2].map(|zone| vec![0, 0x61, 1, zone, 0xFF, 0, 0]));
        assert_eq!(bytes(Cable(1), &RED), [[0, 0x21, 1, 0, 0xFF, 0, 0]]);
        assert_eq!(bytes(Air(1), &Look { brightness: 50, ..RED }), [[0, 0x61, 1, 0, 0x80, 0, 0]]);
        assert_eq!(bytes(PrimeMini, &RED), [[0, 0x21, 0, 0xFF, 0, 0]]);
        assert_eq!(bytes(Rival5, &RED), [[&[0, 0x21, 0xFF, 3][..], &[0xFF, 0, 0].repeat(10)].concat()]);
        assert_eq!(bytes(Rival5, &RAINBOW), [[0, 0x22, 0xFF, 3]]);
    }

    #[test]
    fn classic_mice() {
        for group in [Rival100, Rival110] {
            assert_eq!(bytes(group, &RED), [vec![0, 7, 0, 1], vec![0, 5, 0, 0xFF, 0, 0]]);
            assert_eq!(bytes(group, &BREATHING)[0], [0, 7, 0, 3]);
            assert_eq!(bytes(group, &OFF), [vec![0, 7, 0, 1], vec![0, 5, 0, 0, 0, 0]]);
        }
        assert_eq!(bytes(Rival300, &RED), [vec![0, 7, 1, 1], vec![0, 8, 1, 0xFF, 0, 0], vec![0, 7, 2, 1], vec![0, 8, 2, 0xFF, 0, 0]]);
        let rival_3 = bytes(Rival3, &RED);
        assert_eq!(rival_3[0], [0, 6, 0, 4]);
        assert_eq!(rival_3[1..], [1, 2, 3, 4].map(|zone| vec![0, 5, 0, zone, 0xFF, 0, 0, 0x64]));
        assert_eq!(bytes(Rival3, &Look { brightness: 50, ..RED })[1], [0, 5, 0, 1, 0xFF, 0, 0, 0x32]);
        assert_eq!(bytes(Rival3, &RAINBOW), [[0, 6, 0, 0]]);
        assert_eq!(bytes(Rival3, &BREATHING)[0], [0, 6, 0, 2]);
        assert_eq!(bytes(Prime, &RED), [[&[0, 0x62, 1, 0xFF, 0, 0][..], &[0; 15], &[0xFF]].concat()]);
    }

    #[test]
    fn colour_cycles() {
        let solid = &bytes(Rival310, &RED)[1];
        let mut golden = vec![0u8; 36];
        (golden[1], golden[3], golden[4], golden[5]) = (0x5B, 1, 0xE8, 3);
        (golden[0x14], golden[0x1C], golden[0x1D], golden[0x20]) = (1, 1, 0xFF, 0xFF);
        assert_eq!(*solid, golden);

        assert_eq!(packets(Rival600, &RED).len(), 8);
        let solid = &bytes(Rival600, &RED)[7];
        let mut golden = vec![0u8; 38];
        (golden[1], golden[3], golden[8], golden[9], golden[0x0A]) = (5, 7, 7, 0xE8, 3);
        (golden[0x19], golden[0x1E], golden[0x1F], golden[0x22]) = (1, 1, 0xFF, 0xFF);
        assert_eq!(*solid, golden);

        // Black, the colour, black; again and again.
        let breathing = CYCLE_310.payload(0, &BREATHING);
        assert_eq!((breathing[0x13], breathing[0x1B]), (0, 3));
        assert_eq!(breathing[0x1C..], [0, 0, 0, 0, 0, 0, 0, 0xFF, 0, 0, 0x7F, 0, 0, 0, 0x7F]);
        let rainbow = CYCLE_600.payload(0, &Look { brightness: 1, ..RAINBOW });
        assert_eq!((rainbow[0x18], rainbow[0x1D], rainbow.len()), (0, 4, 0x1E + 19));
        assert_eq!(rainbow[0x1E..], [3, 0, 0, 3, 0, 0, 0, 0, 3, 0, 0x55, 0, 0, 3, 0x55, 3, 0, 0, 0x55]);
        assert_eq!(CYCLE_310.payload(0, &Look { on: false, ..RAINBOW })[0x1B..], [1, 0, 0, 0, 0, 0, 0, 0]);
    }

    #[test]
    fn mousepads() {
        let sent = packets(Qck, &RED);
        #[rustfmt::skip]
        let golden = [
            0, 0x0E, 0, 2, 0, 0xFF, 0, 0, 0xFF, 0x32, 0xC8, 0, 0, 0, 1, 0, 0,
            0xFF, 0, 0, 0xFF, 0x32, 0xC8, 0, 0, 1, 1, 0, 1,
        ];
        assert_eq!(sent, [Packet { report: Report::Feature, bytes: golden.into() }, output(&[0x0D])]);
    }

    #[test]
    fn zone_keyboards() {
        assert_eq!(bytes(Apex3, &RED), [vec![0, 0x0A, 0, 0x64], [&[0, 0x0B, 0][..], &[0xFF, 0, 0].repeat(10)].concat()]);
        assert_eq!(bytes(Apex3, &OFF), [[0, 0x0A, 0, 0]]);
        assert_eq!(bytes(Apex3Tkl, &RED), [[&[0, 0x21, 0xFF][..], &[0xFF, 0, 0].repeat(8)].concat(), vec![0, 0x23, 0x10]]);
        assert_eq!(bytes(Apex3Tkl, &RAINBOW)[0][..3], [0, 0x22, 0xFF]);
        assert_eq!(bytes(Apex3Tkl, &OFF), [[0, 0x23, 0]]);
    }

    #[test]
    fn keyboards_with_a_light_per_key() {
        assert_eq!(keys_payload(0x3A, &[4, 5], [0xFF, 0, 0]), [0x3A, 2, 4, 0xFF, 0, 0, 5, 0xFF, 0, 0]);
        assert_eq!(keys().len(), 112);
        for (generation, command, start, release) in
            [(Gen::One, 0x3A, false, 0x3B), (Gen::Two, 0x40, false, 0x3B), (Gen::Three, 0x40, true, 0x41), (Gen::Air, 0x61, true, 0x41)]
        {
            let sent = packets(Apex(generation), &RED);
            assert_eq!(sent.first() == Some(&Packet::feature(&[0x4B])), start);
            let colors = sent.last().unwrap();
            assert_eq!((colors.report, &colors.bytes[..7]), (Report::Feature, &[0, command, 112, 4, 0xFF, 0, 0][..]));
            assert_eq!(colors.bytes.len(), 451);
            assert_eq!(packets(Apex(generation), &OWN), [output(&[release])]);
        }
    }

    #[test]
    fn own_lighting_writes_no_colour() {
        for &(_, group, name) in MODELS {
            let sent = bytes(group, &OWN);
            match group {
                Apex3 => assert_eq!(sent, [[0, 0x0A, 0, 0x64]]),
                Apex3Tkl => assert_eq!(sent, [[0, 0x23, 0x10]]),
                Apex(_) => assert!(matches!(sent[..], [ref only] if matches!(only[..], [0, 0x3B | 0x41]))),
                _ => assert!(sent.is_empty(), "{name}"),
            }
        }
    }

    fn all_groups() -> impl Iterator<Item = Group> {
        MODELS.iter().map(|(_, group, _)| *group).chain([Apex(Gen::Three)])
    }

    #[test]
    fn every_packet_of_a_group_passes() {
        for group in all_groups() {
            for effect in [Effect::Solid, Effect::Breathing, Effect::Rainbow, Effect::Device] {
                for (on, color, brightness) in [(true, 0x00FF_FFFF, 100), (true, 0, 1), (true, 0x0012_3456, 55), (false, 0x00FF_FFFF, 100)]
                {
                    for packet in packets(group, &Look { on, effect, color, brightness, speed: 100, tinted: false }) {
                        assert!(allowed(group, &packet), "{group:?} {packet:02X?}");
                    }
                }
            }
            assert!(query(group).is_none_or(|query| allowed(group, &query)));
        }
    }

    #[test]
    fn nothing_else_passes() {
        // Saving, DPI, polling rate, buttons, default lighting, resets: refused for every group.
        #[rustfmt::skip]
        let never: &[&[u8]] = &[
            &[], &[0x03, 0, 1, 7, 0, 0x42], &[0x04, 0, 1], &[0x06, 0, 8], &[0x06, 0, 6], &[0x09], &[0x09, 0], &[0x0B, 0, 1, 1, 8],
            &[0x11, 0], &[0x51, 0], &[0x59], &[0x59, 0], &[0x27, 0], &[0x27, 1, 0], &[0x67, 0], &[0x2D], &[0x6D], &[0x2D, 1, 1, 8],
            &[0x31, 0], &[0x53, 0, 1, 7, 0, 0x42], &[0x54, 0, 1], &[0x5D, 1], &[0x5F, 0, 1], &[0x61, 1, 0, 8], &[0x62, 0xFF], &[0x63, 5],
            &[0x63, 0x0F, 1, 0, 0, 0, 0, 0], &[0x23, 0x0F, 1, 0, 0, 0, 0, 0], &[0x65], &[0x89, 0], &[0x1C, 0x27, 0, 1, 0xFF, 0, 0],
        ];
        for group in all_groups() {
            for payload in never {
                for report in [Report::Output, Report::Feature, Report::Either] {
                    assert!(!allowed(group, &Packet::new(report, payload)), "{group:?} {payload:02X?}");
                }
            }
            // A report id, or none at all.
            assert!(!allowed(group, &Packet { report: Report::Output, bytes: vec![0x21, 1, 0, 0, 0, 0] }));
            assert!(!allowed(group, &Packet { report: Report::Output, bytes: vec![] }));
        }
        // Fine for one group, something else on another.
        for (group, payload) in [
            (Cable(3), &[0x23, 5][..]),
            (Air(3), &[0x23, 5]),
            (Cable(3), &[0x22, 0xFF]),
            (Air(3), &[0x62, 0xFF]),
            (Cable(1), &[0x21, 1, 1, 0xFF, 0, 0]),
            (Air(3), &[0x61, 1, 3, 0xFF, 0, 0]),
            (Prime, &[0x61, 1, 0, 0xFF, 0, 0]),
            (Wired, &[0x23, 0x65]),
            (Apex3Tkl, &[0x23, 0x11]),
            (Apex(Gen::One), &[0x23, 5]),
            (Apex(Gen::One), &[0x41]),
            (Apex(Gen::Two), &[0x41]),
            (Apex(Gen::Three), &[0x3B]),
        ] {
            assert!(!allowed(group, &output(payload)), "{group:?} {payload:02X?}");
        }
        // A cycle may set nothing but its own fields.
        for (group, cycle, report) in [(Rival310, &CYCLE_310, Report::Either), (Rival600, &CYCLE_600, Report::Feature)] {
            let good = cycle.payload(0, &RED);
            assert!(allowed(group, &Packet::new(report, &good)));
            for at in (0..cycle.colors).filter(|&at| at == 0 || !cycle.uses(at)) {
                let mut bad = good.clone();
                bad[at] ^= 0x40;
                assert!(!allowed(group, &Packet::new(report, &bad)), "{group:?} {at:02X}");
            }
            for bad in [&good[..good.len() - 1], &[&good[..], &[0]].concat()] {
                assert!(!allowed(group, &Packet::new(report, bad)));
            }
        }
        assert!(!allowed(Apex(Gen::One), &Packet::feature(&[0x4B])));
        assert!(!allowed(Apex(Gen::One), &Packet::feature(&keys_payload(0x40, &[4], [0; 3]))));
        assert!(!allowed(Apex(Gen::One), &Packet::feature(&[0x3A, 2, 4, 0, 0, 0])));
    }

    #[test]
    fn replies() {
        let ok = |pid: u16, reply: &[u8]| identified(pid, model(pid).unwrap().0, reply).is_some();
        assert!(ok(0x1836, b"\x901.4.2\0\0") && !ok(0x1836, &[0x90]) && !ok(0x1836, &[0x90, 0]) && !ok(0x1836, b"\x211.4"));
        assert!(ok(0x1702, &[0x21, 1]) && !ok(0x1702, &[1]) && !ok(0x1702, &[0; 64]) && !ok(0x1702, &[0xFF; 64]));
        assert!(ok(0x183A, &[0x92, 0x12]) && ok(0x183A, &[0x92, 0, 0x12]) && !ok(0x183A, &[0xD2, 0x12]));
        assert!(ok(0x1838, &[0xD2, 0x12]) && !ok(0x1838, &[0xD2]) && !ok(0x1838, &[0xD2, 0, 0, 9]) && !ok(0x1838, &[0x40, 0xFF]));
        assert!(ok(0x1724, &[1, 0]) && !ok(0x1724, &[0; 64]) && !ok(0x1724, &[1]));
        assert!(ok(0x1622, &[0xA3, 0x10]) && !ok(0x1622, &[0xA3]) && !ok(0x1622, &[0xA3, 0xFF]) && !ok(0x1622, &[0xA4, 5]));
        // Every group with a question refuses nothing, garbage and a cut reply.
        for &(pid, group, _) in MODELS {
            for reply in [&[][..], &[0], &[0; 64], &[0xFF; 64], &[0x90], &[0x40]] {
                assert_eq!(identified(pid, group, reply), None);
            }
        }
    }

    #[test]
    fn the_firmware_decides_the_generation() {
        assert_eq!(version(b"1.19.7\0\0"), Some((1, 19, 7)));
        assert_eq!(version(b"\x90\x001.2.13 beta\0"), Some((1, 2, 13)));
        for garbage in [&b""[..], b"\x90", b"1.19", b"1.19.", b"a.1.2", b"1.x.2", b"99999999999.1.1", b"\xFF\xFE.1.2"] {
            assert_eq!(version(garbage), None);
        }
        let generation = |pid: u16, reply: &[u8]| identified(pid, model(pid).unwrap().0, reply);
        assert_eq!(generation(0x1614, b"1.19.6"), Some(Apex(Gen::One)));
        assert_eq!(generation(0x1614, b"\x901.19.7"), Some(Apex(Gen::Three)));
        assert_eq!(generation(0x1634, b"\x901.9.20"), Some(Apex(Gen::Two)));
        assert_eq!(generation(0x1620, b"\x902.0.0"), Some(Apex(Gen::Three)));
        // Others stay what they are, whatever their number.
        assert_eq!(generation(0x1610, b"4.1.0"), Some(Apex(Gen::One)));
        assert_eq!(generation(0x1614, b"garbage"), None);
    }

    fn coll(pid: u16, iface: i32, page: u16, output_len: u16, feature_len: u16) -> HidColl {
        HidColl { vid: VID, pid, iface, usage_page: page, usage_id: 1, output_len, feature_len, ..HidColl::default() }
    }

    #[test]
    fn only_the_right_collection_is_used() {
        let fits = |c: HidColl| is_its_collection(model(c.pid).unwrap().0, &c);
        assert!(fits(coll(0x1836, 3, 0xFFC0, 65, 0)));
        assert!(!fits(coll(0x1836, 0, 0xFFC0, 65, 0)) && !fits(coll(0x1836, 3, 0x000C, 65, 0)) && !fits(coll(0x1836, 3, 0xFFC0, 11, 0)));
        assert!(fits(coll(0x1729, 0, 0xFFC0, 33, 0)) && !fits(coll(0x1729, 0, 0x0001, 33, 0)));
        assert!(fits(coll(0x1720, 0, 0xFFC0, 65, 263)) && fits(coll(0x1720, 0, 0xFFC0, 65, 0)) && !fits(coll(0x1720, 0, 0xFFC0, 33, 0)));
        assert!(fits(coll(0x1724, 0, 0xFFC0, 33, 579)) && !fits(coll(0x1724, 0, 0xFFC0, 65, 0)));
        assert!(fits(coll(0x150A, 0, 0xFFC0, 65, 525)) && !fits(coll(0x150A, 0, 0xFFC0, 65, 643)));
        assert!(fits(coll(0x161A, 3, 0xFFC0, 33, 0)) && !fits(coll(0x161A, 3, 0xFFC0, 65, 0)));
        assert!(fits(coll(0x1622, 1, 0xFFC0, 65, 0)) && !fits(coll(0x1622, 3, 0xFFC0, 65, 0)));
        for len in [513, 642, 643] {
            assert!(fits(coll(0x1610, 1, 0xFFC0, 65, len)) && fits(coll(0x1630, 3, 0xFFC0, 65, len)));
        }
        assert!(!fits(coll(0x1610, 1, 0x0001, 65, 643)) && !fits(coll(0x1630, 3, 0xFFC1, 65, 643)));
        assert!(fits(coll(0x183C, 0, 0xFFC0, 65, 0)) && !fits(coll(0x183C, 0, 0xFF00, 65, 0)) && !fits(coll(0x183C, 0, 0xFFC0, 33, 0)));
        assert!(!fits(coll(0x1610, 1, 0xFFC0, 65, 65)) && !fits(coll(0x1630, 1, 0xFFC0, 65, 643)));
    }

    #[test]
    fn the_collection_picks_the_report() {
        let packet = &packets(Rival310, &RED)[0];
        assert_eq!(packet.report_on(&coll(0x1720, 0, 0xFFC0, 65, 263)), Report::Feature);
        assert_eq!(packet.report_on(&coll(0x1720, 0, 0xFFC0, 65, 0)), Report::Output);
        assert!(!packet.fits(&coll(0x1720, 0, 0xFFC0, 33, 0)));
    }

    #[test]
    fn some_mice_wait_for_the_final_look() {
        let target = |pid: u16| Target {
            key: String::new(),
            name: String::new(),
            kind: Kind::Case,
            effects: Vec::new(),
            // No path: `show` returns before it opens anything.
            coll: coll(pid, 0, 0xFFC0, 65, 0),
            data: vec![0],
            current: None,
            level: None,
        };
        for pid in [0x183C, 0x1724] {
            assert_eq!(show(&target(pid), &RED, false), Shown::Yes);
            assert_eq!(show(&target(pid), &OWN, true), Shown::Yes);
        }
        assert!(!waits(Rival310) && !waits(Air(3)));
        assert_eq!(group_of(&target(0x183C)), Some(Rival5));
        // Off is brightness 0 on the Apex 3, black on a mouse.
        assert!((DRIVER.dims)(&target(0x161A)) && !(DRIVER.dims)(&target(0x1838)));
        // Only its own driver lists it, and that one is not shown again by itself.
        assert_eq!((DRIVER.again.is_some(), RIVAL_5.again.is_some()), (true, false));
        assert!(find_volatile(&[target(0x183C).coll]).is_empty());
    }

    #[test]
    fn products_are_listed_once() {
        let mut pids: Vec<u16> = MODELS.iter().map(|(pid, ..)| *pid).collect();
        pids.sort_unstable();
        pids.dedup();
        assert_eq!((MODELS.len(), pids.len()), (79, 79));
        // Sources disagree on these, or no release command is known.
        for left_out in [0x1514, 0x151C, 0x1507, 0x1640, 0x161E, 0x1626, 0x1830, 0x1892, 0x1726, 0x1700] {
            assert_eq!(model(left_out), None);
        }
        assert!(UPDATED.iter().all(|&pid| matches!(model(pid), Some((Apex(_), _)))));
    }
}
