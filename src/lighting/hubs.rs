//! NZXT and Cooler Master lights: the hubs that case fans and strips plug into, and NZXT's Kraken
//! coolers. Not tested on hardware.
//!
//! NZXT, second generation (1E71, 64-byte reports, no extra leading zero, colours G R B):
//!   10 01                                           firmware -> 11 01 ...
//!   20 03                                           lights   -> 21 03 ..., [14] = channels
//!   22 10 ch 00 20*GRB, 22 11 ch 00 20*GRB          the 40 LEDs of a channel, ch = 1 << index
//!   22 A0 ch 00 01 00 00 28 00 00 80 00 32 00 00 01 show them
//! NZXT, first generation (sizes differ between the sources, so every packet fits 64 bytes):
//!   04 ...                                          status, sent unasked: Kraken 2 times a second,
//!                                                   Smart Device 5 times, once it was set up
//!   01 5C, 01 5D                                    Smart Device: set up, that is look for fans and
//!                                                   lights, then report status
//!   02 4B mode 00 speed 19*GRB, 03 21*GRB           Smart Device: 00 fixed, 02 spectrum, 07 breathing
//!   02 4C 00 mode speed GRB 8*RGB                   Kraken: logo, then ring; 06 is breathing here
//! Cooler Master (2516, 65 bytes, unnumbered: a leading zero, colours R G B, brightness 0-FF):
//!   00 80 B4 01                                     Gen 2: firmware -> 80 B4 03 ...
//!   00 80 03 02 FF FF mode speed level R G B        Gen 2, all ports: 01 static, 04 breathing,
//!                                                   08 rainbow, 09 off
//!   00 80 0B 01 p                                   Gen 1: a port -> 80 0B .. p mode ...
//!   00 80 01 01, 00 80 0B 02 p mode 10 speed level R G B
//!                                                   Gen 1, ports 01 02 04 08: 0A static,
//!                                                   04 breathing, 09 rainbow, 0B off
//!   00 80 01 03, 00 80 04 mode 10 speed level R G B Gen 1, 12 V port: 05 static, 03 breathing, 06 off
//!
//! NZXT and Gen 2 forget the look without power; Gen 1 probably saves every change to its flash, so
//! it is written only once a change is final and never again by itself. The same devices take fan
//! and pump speeds (NZXT 02 4D, 6x, 7x), saving, reset and port layout (Cooler Master B0, B1, 06,
//! 0D): `allowed` lets none of them through.
//!
//! Facts from OpenRGB (GPL-2.0-or-later, NZXTHue2Controller, NZXTHue1Controller,
//! NZXTKrakenController, CoolerMasterController), liquidctl (GPL-3.0-or-later, smart_device.py,
//! kraken2.py, kraken3.py), liquidtux (GPL-2.0-or-later, nzxt-grid3.c, nzxt-kraken2.c) and
//! SignalRGB's plugins (no licence); implemented here from those facts.
use super::{Driver, Effect, Kind, Look, Shown, Target, key_of};
use crate::drivers::logitech::physical_key;
use crate::hid::{self, HidColl, HidDev};

pub(super) const DRIVER: Driver = Driver {
    find: |colls| find(colls, true),
    show,
    holds: |_| true,
    again: Some(|target, look| show(target, look, true)),
    blind: |_| false,
    dims: |_| false,
    open: None,
};
/// Cooler Master Gen 1, which keeps its look without power.
pub(super) const SAVING: Driver =
    Driver { find: |colls| find(colls, false), show, holds: |_| true, again: None, blind: |_| false, dims: |_| false, open: None };

const NZXT: u16 = 0x1E71;
const COOLER_MASTER: u16 = 0x2516;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Family {
    /// NZXT's second generation, with the channels to drive.
    Channels(u8),
    /// NZXT Smart Device V1.
    SmartDevice,
    /// NZXT Kraken X42-X72 and M22.
    Kraken,
    Gen2,
    Gen1,
}

/// Product id, family and the name for a device that does not tell its own.
const NZXT_MODELS: &[(u16, Family, &str)] = &[
    (0x2001, Family::Channels(4), "NZXT HUE 2"),
    (0x2002, Family::Channels(2), "NZXT HUE 2 Ambient"),
    (0x2005, Family::Channels(3), "NZXT N7 Z390"),
    (0x200B, Family::Channels(3), "NZXT N7 B550"),
    (0x2006, Family::Channels(2), "NZXT Smart Device V2"),
    (0x200D, Family::Channels(2), "NZXT Smart Device V2"),
    (0x200F, Family::Channels(2), "NZXT Smart Device V2"),
    (0x2009, Family::Channels(2), "NZXT RGB & Fan Controller"),
    (0x200E, Family::Channels(2), "NZXT RGB & Fan Controller"),
    (0x2010, Family::Channels(2), "NZXT RGB & Fan Controller"),
    (0x2011, Family::Channels(6), "NZXT RGB & Fan Controller"),
    (0x2019, Family::Channels(6), "NZXT RGB & Fan Controller"),
    (0x201F, Family::Channels(6), "NZXT RGB & Fan Controller"),
    (0x2020, Family::Channels(6), "NZXT RGB & Fan Controller"),
    (0x2012, Family::Channels(3), "NZXT RGB Controller"),
    (0x2021, Family::Channels(3), "NZXT RGB Controller"),
    (0x201B, Family::Channels(6), "NZXT N7 B650E"),
    // The header and the ring. The sources disagree on the third channel, the logo.
    (0x2007, Family::Channels(2), "NZXT Kraken X3"),
    (0x2014, Family::Channels(2), "NZXT Kraken X3"),
    // The header: the pump has a screen instead of lights.
    (0x3008, Family::Channels(1), "NZXT Kraken Z3"),
    (0x1714, Family::SmartDevice, "NZXT Smart Device"),
    (0x170E, Family::Kraken, "NZXT Kraken X2"),
    (0x1715, Family::Kraken, "NZXT Kraken M22"),
];
const COOLER_MASTER_MODELS: &[(u16, Family, &str)] = &[
    (0x0173, Family::Gen2, "Cooler Master ARGB Gen 2 A1"),
    (0x01C9, Family::Gen2, "Cooler Master ARGB Gen 2 A1 V2"),
    (0x01CB, Family::Gen2, "Cooler Master ARGB Gen 2 A1 Mini"),
    (0x1011, Family::Gen1, "Cooler Master ARGB Controller"),
];

/// The serial numbers of Gen 1's firmwares 0023 and 0028. OpenRGB leaves every other firmware alone.
const GEN1_FIRMWARES: [&str; 2] = ["A202011171238", "A202105291658"];

const WRITE_MS: u32 = 250;
const REPLY_MS: u64 = 500;
/// Gen 2's answer to a new look; OpenRGB waits 150 ms.
const ACK_MS: u64 = 250;
/// The middle one of five animation speeds, the same in all families.
const SPEED: u8 = 2;
/// Gen 1's addressable ports.
const PORTS: [u8; 4] = [1, 2, 4, 8];

/// The family and fallback name of a collection that takes its packets.
fn model(c: &HidColl) -> Option<(Family, &'static str)> {
    let models = match c.vid {
        NZXT => NZXT_MODELS,
        COOLER_MASTER => COOLER_MASTER_MODELS,
        _ => return None,
    };
    let &(_, family, name) = models.iter().find(|(pid, ..)| *pid == c.pid)?;
    let collection = (c.page(), c.usage(), c.out_len());
    let fits = match family {
        // No source names the usage.
        Family::Channels(_) => c.page() >= 0xFF00 && c.out_len() == 64,
        Family::SmartDevice | Family::Kraken => matches!(c.out_len(), 64 | 65),
        Family::Gen2 => c.iface == 1 && collection == (0xFF01, 1, 65),
        // A device with a single interface has no number in its path.
        Family::Gen1 => matches!(c.iface, 0 | -1) && collection == (0xFF00, 1, 65),
    };
    fits.then_some((family, name))
}

/// The last gate before the device: only the commands above, in the shape built here.
fn allowed(family: Family, packet: &[u8]) -> bool {
    let silent = |rest: &[u8]| rest.iter().all(|&b| b == 0);
    let driven = |channel: u8, known: u8| channel.is_power_of_two() && channel.trailing_zeros() < u32::from(known);
    match (family, packet) {
        (Family::Channels(_), [0x10, 0x01] | [0x20, 0x03]) => true,
        (Family::Channels(known), [0x22, 0x10 | 0x11, channel, 0, colors @ ..]) => driven(*channel, known) && colors.len() == 60,
        (Family::Channels(known), [0x22, 0xA0, channel, rest @ ..]) => driven(*channel, known) && *rest == APPLY,
        (Family::SmartDevice, [0x01, 0x5C | 0x5D]) => true,
        (Family::SmartDevice, [0x02, 0x4B, 0 | 2 | 7, 0, SPEED, colors @ ..]) => colors.len() == 57,
        (Family::SmartDevice, [0x03, colors @ ..]) => colors.len() == 63,
        (Family::Kraken, [0x02, 0x4C, 0, 0 | 2 | 6, SPEED, colors @ ..]) => colors.len() == 27,
        (Family::Gen2, [0, 0x80, 0xB4, 0x01]) => true,
        (Family::Gen2, [0, 0x80, 0x03, 0x02, 0xFF, 0xFF, 1 | 4 | 8, SPEED, _, _, _, _]) => true,
        (Family::Gen2, [0, 0x80, 0x03, 0x02, 0xFF, 0xFF, 9, rest @ ..]) => rest.len() == 5 && silent(rest),
        (Family::Gen1, [0, 0x80, 0x01, 0x01 | 0x03]) => true,
        (Family::Gen1, [0, 0x80, 0x0B, 0x01, port]) => PORTS.contains(port),
        (Family::Gen1, [0, 0x80, 0x0B, 0x02, port, 0x04 | 0x09 | 0x0A, 0x10, SPEED, _, _, _, _]) => PORTS.contains(port),
        (Family::Gen1, [0, 0x80, 0x0B, 0x02, port, 0x0B, rest @ ..]) => PORTS.contains(port) && rest.len() == 6 && silent(rest),
        (Family::Gen1, [0, 0x80, 0x04, 0x03 | 0x05, 0x00 | 0x10, SPEED, _, _, _, _]) => true,
        (Family::Gen1, [0, 0x80, 0x04, 0x06, rest @ ..]) => rest.len() == 6 && silent(rest),
        _ => false,
    }
}

fn send(d: &HidDev, family: Family, packet: &[u8]) -> bool {
    allowed(family, packet) && d.write_strict(packet, WRITE_MS)
}

fn ask<T>(d: &HidDev, family: Family, packet: &[u8], timeout_ms: u64, parse: impl Fn(&[u8]) -> Option<T>) -> Option<T> {
    let fits = packet.len() <= d.coll().out_len() as usize;
    if allowed(family, packet) && fits { d.ask(packet, timeout_ms, parse) } else { None }
}

// ---- packets -----------------------------------------------------------------------------------

/// "Show the LEDs", after the channel. The values beyond the channel are the same in OpenRGB and
/// SignalRGB, and explained in neither.
const APPLY: [u8; 13] = [0, 0x01, 0, 0, 0x28, 0, 0, 0x80, 0, 0x32, 0, 0, 0x01];

fn join(head: &[u8], colors: &[u8]) -> Vec<u8> {
    [head, colors].concat()
}

/// Everything to write for a look, in order; nothing for the device's own lighting.
fn packets(family: Family, channels: &[u8], look: &Look) -> Vec<Vec<u8>> {
    if look.on && look.effect == Effect::Device {
        return Vec::new();
    }
    match family {
        Family::Channels(_) => channels.iter().flat_map(|&channel| channel_packets(channel, look)).collect(),
        Family::SmartDevice => {
            let (mode, [r, g, b]) = first_generation(look, 7);
            vec![join(&[0x02, 0x4B, mode, 0, SPEED], &[g, r, b].repeat(19)), join(&[0x03], &[g, r, b].repeat(21))]
        }
        Family::Kraken => {
            let (mode, [r, g, b]) = first_generation(look, 6);
            vec![join(&[0x02, 0x4C, 0, mode, SPEED, g, r, b], &[r, g, b].repeat(8))]
        }
        Family::Gen2 => vec![gen2_packet(look)],
        Family::Gen1 => gen1_packets(look),
    }
}

fn channel_packets(channel: u8, look: &Look) -> [Vec<u8>; 3] {
    let [r, g, b] = look.dimmed();
    let colors = [g, r, b].repeat(20);
    [join(&[0x22, 0x10, channel, 0], &colors), join(&[0x22, 0x11, channel, 0], &colors), join(&[0x22, 0xA0, channel], &APPLY)]
}

/// Mode and colour. Off is black; the spectrum has neither a colour nor a brightness.
fn first_generation(look: &Look, breathing: u8) -> (u8, [u8; 3]) {
    match look.effect {
        Effect::Breathing if look.on => (breathing, look.dimmed()),
        Effect::Rainbow if look.on => (2, [0; 3]),
        _ => (0, look.dimmed()),
    }
}

fn gen2_packet(look: &Look) -> Vec<u8> {
    let head = [0, 0x80, 0x03, 0x02, 0xFF, 0xFF];
    if !look.on {
        return join(&head, &[0x09, 0, 0, 0, 0, 0]);
    }
    let mode = match look.effect {
        Effect::Breathing => 0x04,
        Effect::Rainbow => 0x08,
        _ => 0x01,
    };
    let [r, g, b] = look.rgb();
    join(&head, &[mode, SPEED, look.level(0xFF), r, g, b])
}

fn gen1_packets(look: &Look) -> Vec<Vec<u8>> {
    let [r, g, b] = look.rgb();
    // The 12 V port has no rainbow: it breathes in random colours (color index 0) meanwhile.
    let (mode, plain_mode, plain_index) = match look.effect {
        Effect::Breathing => (0x04, 0x03, 0x10),
        Effect::Rainbow => (0x09, 0x03, 0x00),
        _ => (0x0A, 0x05, 0x10),
    };
    let port_look = |mode: u8, index: u8, off: u8| {
        if look.on { [mode, index, SPEED, look.level(0xFF), r, g, b] } else { [off, 0, 0, 0, 0, 0, 0] }
    };
    let mut list = vec![vec![0, 0x80, 0x01, 0x01]];
    list.extend(PORTS.map(|port| join(&[0, 0x80, 0x0B, 0x02, port], &port_look(mode, 0x10, 0x0B))));
    list.push(vec![0, 0x80, 0x01, 0x03]);
    list.push(join(&[0, 0x80, 0x04], &port_look(plain_mode, plain_index, 0x06)));
    list
}

// ---- replies -----------------------------------------------------------------------------------

/// The channels to drive: those the device has, of the ones known for its model.
fn channels(reply: &[u8], known: u8) -> Option<Vec<u8>> {
    let count = *reply.get(14).filter(|_| reply.starts_with(&[0x21, 0x03]))?;
    (1..=8).contains(&count).then(|| (0..count.min(known)).map(|channel| 1 << channel).collect())
}

fn gen2_reply(reply: &[u8], command: u8) -> Option<()> {
    reply.starts_with(&[0x80, command, 0x03]).then_some(())
}

/// The first port of a Gen 1 hub shows a mode it can have (FE and FF: a program's or the
/// motherboard's colours).
fn gen1_reply(reply: &[u8]) -> Option<()> {
    let mode = reply.get(4).filter(|_| reply.starts_with(&[0x80, 0x0B]))?;
    matches!(mode, 0x01..=0x06 | 0x08..=0x0B | 0xFE | 0xFF).then_some(())
}

/// A status report of NZXT's first generation.
fn is_status(report: &[u8]) -> bool {
    report.len() >= 15 && report[0] == 0x04
}

// ---- driver ------------------------------------------------------------------------------------

/// The device's own name. Most NZXT devices call themselves "NZXT USB Device": a Kraken and a Smart
/// Device in one case would be taken for one light.
fn name_of(product: String, model: &str) -> String {
    if product.is_empty() || product.to_lowercase().ends_with("usb device") { model.to_string() } else { product }
}

/// The channels of a device that answers as its family does; None: it is not listed.
fn identify(c: &HidColl, family: Family) -> Option<Vec<u8>> {
    let d = HidDev::open(c)?;
    match family {
        Family::Channels(known) => {
            ask(&d, family, &[0x10, 0x01], REPLY_MS, |reply| reply.starts_with(&[0x11, 0x01]).then_some(()))?;
            return ask(&d, family, &[0x20, 0x03], REPLY_MS, |reply| channels(reply, known));
        }
        Family::Kraken => d.read(1500).filter(|report| is_status(report)).map(|_| ())?,
        Family::Gen2 => ask(&d, family, &[0, 0x80, 0xB4, 0x01], REPLY_MS, |reply| gen2_reply(reply, 0xB4))?,
        Family::Gen1 => {
            d.serial().filter(|serial| GEN1_FIRMWARES.contains(&serial.as_str()))?;
            ask(&d, family, &[0, 0x80, 0x0B, 0x01, PORTS[0]], REPLY_MS, gen1_reply)?;
        }
        // Silent until it is set up, and no question is known that changes nothing: the product id
        // and the report size have to do.
        Family::SmartDevice => {}
    }
    Some(Vec::new())
}

fn find(colls: &[HidColl], volatile: bool) -> Vec<Target> {
    let mut found: Vec<Target> = Vec::new();
    for c in colls {
        let Some((family, fallback)) = model(c).filter(|(family, _)| (*family != Family::Gen1) == volatile) else { continue };
        let name = name_of(hid::product_string(c), fallback);
        let key = key_of(c.vid, &name);
        if found.iter().any(|target| target.key == key && physical_key(&target.coll) == physical_key(c)) {
            continue;
        }
        let Some(data) = identify(c, family) else { continue };
        let effects = match family {
            Family::Channels(_) => vec![Effect::Solid],
            _ => vec![Effect::Solid, Effect::Breathing, Effect::Rainbow],
        };
        found.push(Target { key, name, kind: Kind::Case, effects, coll: c.clone(), data, current: None, level: None });
    }
    found
}

/// After a power cut a Smart Device obeys only once it was told to look for its fans and lights;
/// from then on it reports its status. One that does is left alone, so this happens once.
fn set_up_smart_device(d: &HidDev) {
    if d.read(300).is_some_and(|report| is_status(&report)) {
        return;
    }
    // The search takes the device up to a few seconds, and the first report ends it.
    if send(d, Family::SmartDevice, &[0x01, 0x5C]) && send(d, Family::SmartDevice, &[0x01, 0x5D]) {
        d.read(3000);
    }
}

fn show(target: &Target, look: &Look, settled: bool) -> Shown {
    let Some((family, _)) = model(&target.coll) else { return Shown::Failed };
    let packets = packets(family, &target.data, look);
    if packets.is_empty() || (family == Family::Gen1 && !settled) {
        return Shown::Yes;
    }
    let Some(d) = HidDev::open(&target.coll) else { return Shown::Failed };
    if family == Family::SmartDevice && settled {
        set_up_smart_device(&d);
    }
    let shown = packets.iter().all(|packet| match family {
        Family::Gen2 => ask(&d, family, packet, ACK_MS, |reply| gen2_reply(reply, 0x03)).is_some(),
        _ => send(&d, family, packet),
    });
    if shown { Shown::Yes } else { Shown::Failed }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Look = Look { on: true, effect: Effect::Solid, color: 0x0000_00FF, brightness: 100, speed: 100, tinted: false };
    const OFF: Look = Look { on: false, ..RED };
    const FAMILIES: [Family; 5] = [Family::Channels(6), Family::SmartDevice, Family::Kraken, Family::Gen2, Family::Gen1];

    fn with(effect: Effect) -> Look {
        Look { effect, ..RED }
    }

    #[test]
    fn red_on_nzxt_channels() {
        let list = packets(Family::Channels(2), &[1, 2], &RED);
        assert_eq!(list.len(), 6);
        assert_eq!(list[0], join(&[0x22, 0x10, 0x01, 0x00], &[0x00, 0xFF, 0x00].repeat(20)));
        assert_eq!(list[1], join(&[0x22, 0x11, 0x01, 0x00], &[0x00, 0xFF, 0x00].repeat(20)));
        assert_eq!(list[2], [0x22, 0xA0, 1, 0, 1, 0, 0, 0x28, 0, 0, 0x80, 0, 0x32, 0, 0, 1]);
        assert_eq!(list[5], [0x22, 0xA0, 2, 0, 1, 0, 0, 0x28, 0, 0, 0x80, 0, 0x32, 0, 0, 1]);
        // No brightness of its own: the colour is dimmed.
        let half = packets(Family::Channels(1), &[1], &Look { brightness: 50, color: 0x0040_80FF, ..RED });
        assert_eq!(half[0][4..7], [0x40, 0x80, 0x20]);
        assert_eq!(packets(Family::Channels(1), &[1], &OFF)[1], join(&[0x22, 0x11, 1, 0], &[0; 60]));
    }

    #[test]
    fn looks_on_the_first_nzxt_generation() {
        let red = packets(Family::SmartDevice, &[], &RED);
        assert_eq!(red[0], join(&[0x02, 0x4B, 0, 0, 2], &[0x00, 0xFF, 0x00].repeat(19)));
        assert_eq!(red[1], join(&[0x03], &[0x00, 0xFF, 0x00].repeat(21)));
        // The logo is G R B, the ring R G B.
        assert_eq!(packets(Family::Kraken, &[], &RED), [join(&[0x02, 0x4C, 0, 0, 2, 0x00, 0xFF, 0x00], &[0xFF, 0x00, 0x00].repeat(8))]);
        // Breathing has another number on each.
        assert_eq!(packets(Family::SmartDevice, &[], &with(Effect::Breathing))[0][..8], [0x02, 0x4B, 7, 0, 2, 0x00, 0xFF, 0x00]);
        assert_eq!(packets(Family::Kraken, &[], &with(Effect::Breathing))[0][..8], [0x02, 0x4C, 0, 6, 2, 0x00, 0xFF, 0x00]);
        assert_eq!(packets(Family::Kraken, &[], &with(Effect::Rainbow))[0], join(&[0x02, 0x4C, 0, 2, 2], &[0; 27]));
        // Off is black, whatever the effect was.
        let off = Look { on: false, ..with(Effect::Rainbow) };
        assert_eq!(packets(Family::Kraken, &[], &off)[0], join(&[0x02, 0x4C, 0, 0, 2], &[0; 27]));
        assert_eq!(packets(Family::SmartDevice, &[], &off)[0], join(&[0x02, 0x4B, 0, 0, 2], &[0; 57]));
    }

    #[test]
    fn looks_on_cooler_master_gen_2() {
        let packet = |look: &Look| packets(Family::Gen2, &[], look).concat();
        assert_eq!(packet(&RED), [0, 0x80, 0x03, 0x02, 0xFF, 0xFF, 0x01, 0x02, 0xFF, 0xFF, 0, 0]);
        assert_eq!(packet(&OFF), [0, 0x80, 0x03, 0x02, 0xFF, 0xFF, 0x09, 0, 0, 0, 0, 0]);
        let dim = Look { brightness: 20, color: 0x0056_3412, ..with(Effect::Breathing) };
        assert_eq!(packet(&dim), [0, 0x80, 0x03, 0x02, 0xFF, 0xFF, 0x04, 0x02, 51, 0x12, 0x34, 0x56]);
        assert_eq!(packet(&with(Effect::Rainbow))[6..9], [0x08, 0x02, 0xFF]);
    }

    #[test]
    fn looks_on_cooler_master_gen_1() {
        let red = packets(Family::Gen1, &[], &RED);
        assert_eq!(red.len(), 7);
        assert_eq!(red[0], [0, 0x80, 0x01, 0x01]);
        assert_eq!(red[1], [0, 0x80, 0x0B, 0x02, 0x01, 0x0A, 0x10, 0x02, 0xFF, 0xFF, 0, 0]);
        assert_eq!(red[1..5].iter().map(|packet| packet[4]).collect::<Vec<_>>(), PORTS);
        assert_eq!(red[5..], [vec![0, 0x80, 0x01, 0x03], vec![0, 0x80, 0x04, 0x05, 0x10, 0x02, 0xFF, 0xFF, 0, 0]]);
        let off = packets(Family::Gen1, &[], &OFF);
        assert_eq!(off[4], [0, 0x80, 0x0B, 0x02, 0x08, 0x0B, 0, 0, 0, 0, 0, 0]);
        assert_eq!(off[6], [0, 0x80, 0x04, 0x06, 0, 0, 0, 0, 0, 0]);
        let rainbow = packets(Family::Gen1, &[], &with(Effect::Rainbow));
        assert_eq!((rainbow[1][5], rainbow[6][3], rainbow[6][4]), (0x09, 0x03, 0x00));
    }

    #[test]
    fn every_packet_passes_the_gate_and_fits() {
        for family in FAMILIES {
            for effect in [Effect::Solid, Effect::Breathing, Effect::Rainbow, Effect::Device] {
                for (on, color, brightness) in [(true, 0, 1), (true, 0x00FF_FFFF, 100), (true, 0x004D_B0B1, 50), (false, 0x00FF_FFFF, 100)]
                {
                    let list = packets(family, &[1, 2, 4, 8, 16, 32], &Look { on, effect, color, brightness, speed: 100, tinted: false });
                    // The device's own lighting writes nothing, but it can be switched off.
                    assert_eq!(list.is_empty(), on && effect == Effect::Device);
                    let longest = if matches!(family, Family::Gen1 | Family::Gen2) { 65 } else { 64 };
                    assert!(list.iter().all(|packet| allowed(family, packet) && packet.len() <= longest));
                }
            }
        }
        for (family, question) in [
            (Family::Channels(1), &[0x10, 0x01][..]),
            (Family::Channels(1), &[0x20, 0x03]),
            (Family::SmartDevice, &[0x01, 0x5C]),
            (Family::SmartDevice, &[0x01, 0x5D]),
            (Family::Gen2, &[0, 0x80, 0xB4, 0x01]),
            (Family::Gen1, &[0, 0x80, 0x0B, 0x01, 0x01]),
        ] {
            assert!(allowed(family, question));
            assert!(FAMILIES.iter().filter(|other| allowed(**other, question)).count() == 1);
        }
    }

    #[test]
    fn nothing_else_passes() {
        let padded = |head: &[u8], len: usize| {
            let mut packet = head.to_vec();
            packet.resize(len.max(head.len()), 0);
            packet
        };
        // Fan and pump speeds, the screen, stored effects, the newer hubs, a wrong first byte.
        let nzxt: Vec<Vec<u8>> =
            (0x00..=0xFF).filter(|id| ![0x01, 0x02, 0x03, 0x10, 0x20, 0x22].contains(id)).map(|id| vec![id, 0x01]).collect();
        let fans = [&[0x02, 0x4D, 0x80, 20, 100][..], &[0x02, 0x4D, 0x40, 0, 0], &[0x62, 0x01, 0x01, 100], &[0x72, 0x01, 0, 0, 50]];
        // Save, reset, a firmware or id write, port layout, another program's or the motherboard's colours.
        let master = [
            &[0, 0x80, 0xB0, 0x02][..],
            &[0, 0x80, 0xB0, 0x01],
            &[0, 0x80, 0xB1, 0x02, 0x02],
            &[0, 0x80, 0xB2, 0x02],
            &[0, 0x80, 0xB4, 0x02],
            &[0, 0x80, 0xB5, 0x02],
            &[0, 0x80, 0xB6, 0x02],
            &[0, 0x80, 0xC0, 0x02],
            &[0, 0x80, 0x06, 0x02, 0x01],
            &[0, 0x80, 0x08, 0x02],
            &[0, 0x80, 0x0C, 0x02],
            &[0, 0x80, 0x0D, 0x02, 0x01, 0x30, 0x01],
            &[0, 0x80, 0x10, 0x02],
            &[0, 0x80, 0x11, 0x02],
            &[0, 0x80, 0x17, 0x02],
            &[0, 0x80, 0x01, 0x02],
            &[0, 0x80, 0x01, 0x04, 0x01],
            &[0, 0x80, 0x0B, 0x02, 0x01, 0xFF, 0x10, 0x02, 0xFF, 0xFF, 0, 0],
            &[0, 0x80, 0x03, 0x02, 0xFF, 0xFF, 0xC0, 0x02, 0xFF, 0xFF, 0, 0],
            &[0x50, 0x55],
            &[0, 0x50, 0x55],
        ];
        for family in FAMILIES {
            assert!(!allowed(family, &[]) && !allowed(family, &[0; 65]));
            for bad in nzxt.iter().map(Vec::as_slice).chain(fans).chain(master) {
                for len in [0, 12, 32, 62, 64, 65] {
                    assert!(!allowed(family, &padded(bad, len)), "{family:?} {bad:02X?}");
                }
            }
        }
        // Gen 2 has other uses for the commands of Gen 1.
        assert!(!packets(Family::Gen1, &[], &RED).iter().any(|packet| allowed(Family::Gen2, packet)));
        // Several channels in one, a colour packet cut short.
        assert!(!allowed(Family::Channels(2), &join(&[0x22, 0x10, 3, 0], &[0; 60])));
        assert!(!allowed(Family::Channels(2), &[0x22, 0x10, 1, 0, 0xFF]));
        // A channel the model is not known to have: the logo of a Kraken X3.
        assert!(!allowed(Family::Channels(2), &join(&[0x22, 0x10, 4, 0], &[0; 60])));
        assert!(!allowed(Family::Channels(2), &join(&[0x22, 0xA0, 4], &APPLY)));
    }

    #[test]
    fn replies_are_checked() {
        let mut reply = vec![0x21, 0x03];
        reply.resize(64, 0);
        assert_eq!(channels(&reply, 2), None);
        reply[14] = 2;
        assert_eq!((channels(&reply, 2), channels(&reply, 6)), (Some(vec![1, 2]), Some(vec![1, 2])));
        // A Kraken X has a third channel that is not driven.
        reply[14] = 3;
        assert_eq!(channels(&reply, 2), Some(vec![1, 2]));
        reply[14] = 0xFF;
        assert_eq!(channels(&reply, 6), None);
        assert_eq!((channels(&reply[..14], 2), channels(&[], 2), channels(&[2; 64], 2)), (None, None, None));

        assert_eq!(gen2_reply(&[0x80, 0xB4, 0x03, 0x12, 0x01], 0xB4), Some(()));
        for bad in [&[][..], &[0x80, 0xB4], &[0x80, 0xB4, 0x01], &[0x80, 0x03, 0x03], &[0xFF; 64], &[0; 64]] {
            assert_eq!(gen2_reply(bad, 0xB4), None);
        }
        assert_eq!(gen1_reply(&[0x80, 0x0B, 0x01, 0x01, 0x0A, 0x10]), Some(()));
        assert_eq!(gen1_reply(&[0x80, 0x0B, 0x01, 0x01, 0xFF]), Some(()));
        for bad in [&[][..], &[0x80, 0x0B, 0x01, 0x01], &[0x80, 0x0B, 0x01, 0x01, 0x00], &[0x80, 0x0B, 0, 1, 0x40], &[4; 64], &[0xFF; 64]] {
            assert_eq!(gen1_reply(bad), None);
        }
        assert!(is_status(&[4; 17]) && !is_status(&[4; 14]) && !is_status(&[2; 64]) && !is_status(&[]));
    }

    #[test]
    fn collections_are_matched_exactly() {
        let coll = |vid, pid, iface, usage_page, output_len| HidColl {
            vid,
            pid,
            iface,
            usage_page,
            usage_id: 1,
            output_len,
            input_len: output_len,
            ..HidColl::default()
        };
        let family = |c: HidColl| model(&c).map(|(family, _)| family);
        assert_eq!(family(coll(NZXT, 0x2006, 0, 0xFF00, 64)), Some(Family::Channels(2)));
        assert_eq!(family(coll(NZXT, 0x1714, -1, 0xFF00, 65)), Some(Family::SmartDevice));
        assert_eq!(family(coll(COOLER_MASTER, 0x01CB, 1, 0xFF01, 65)), Some(Family::Gen2));
        assert_eq!(family(coll(COOLER_MASTER, 0x1011, -1, 0xFF00, 65)), Some(Family::Gen1));
        for other in [
            // Another size, page, interface or maker.
            coll(NZXT, 0x2006, 0, 0xFF00, 65),
            coll(NZXT, 0x2006, 0, 0x0001, 64),
            coll(NZXT, 0x170E, 0, 0xFF00, 33),
            coll(COOLER_MASTER, 0x0173, 0, 0xFF01, 65),
            coll(COOLER_MASTER, 0x0173, 1, 0xFF00, 65),
            coll(COOLER_MASTER, 0x1011, 1, 0xFF00, 65),
            coll(0x1532, 0x2006, 0, 0xFF00, 64),
            // Left out: the sources disagree, or changes go to the flash.
            coll(NZXT, 0x2022, 0, 0xFF00, 64),
            coll(NZXT, 0x3012, 0, 0xFF00, 64),
            coll(NZXT, 0x3014, 0, 0xFF00, 64),
            coll(COOLER_MASTER, 0x004F, 1, 0xFF00, 65),
            coll(COOLER_MASTER, 0x1000, 0, 0xFF00, 65),
        ] {
            assert_eq!(family(other), None);
        }
    }

    #[test]
    fn nothing_is_written_while_gen_1_is_dragged() {
        // Neither look reaches the device: `show` returns before opening it.
        let coll = HidColl { vid: COOLER_MASTER, pid: 0x1011, usage_page: 0xFF00, usage_id: 1, output_len: 65, ..HidColl::default() };
        let target = Target {
            key: "light:test".into(),
            name: "Test".into(),
            kind: Kind::Case,
            effects: vec![Effect::Solid],
            coll,
            data: Vec::new(),
            current: None,
            level: None,
        };
        assert_eq!(show(&target, &RED, false), Shown::Yes);
        assert_eq!(show(&target, &with(Effect::Device), true), Shown::Yes);
        const { assert!(DRIVER.again.is_some() && SAVING.again.is_none()) };
    }

    #[test]
    fn devices_without_a_name_are_told_apart() {
        let name = |product: &str, pid: u16| {
            let c = HidColl { vid: NZXT, pid, usage_page: 0xFF00, output_len: 64, ..HidColl::default() };
            name_of(product.into(), model(&c).unwrap().1)
        };
        assert_eq!(name("NZXT USB Device", 0x170E), "NZXT Kraken X2");
        assert_eq!(name("NZXT USB Device", 0x1714), "NZXT Smart Device");
        assert_eq!(name("", 0x2006), "NZXT Smart Device V2");
        assert_eq!(name("NZXT RGB Controller", 0x2012), "NZXT RGB Controller");
    }

    #[test]
    fn products_are_listed_once() {
        for (models, count) in [(NZXT_MODELS, 23), (COOLER_MASTER_MODELS, 4)] {
            let mut pids: Vec<u16> = models.iter().map(|(pid, ..)| *pid).collect();
            pids.sort_unstable();
            pids.dedup();
            assert_eq!((models.len(), pids.len()), (count, count));
        }
    }
}
