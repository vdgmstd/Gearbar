//! Lian Li Uni Hubs (SL, AL, SL-Infinity, SL V2) and the Strimer L-Connect. Not tested on hardware.
//!
//! Output report E0 on interface 1, usage FF72/00A1. Each port has its LEDs (in R,B,G order) and
//! an effect, and gets both in turn:
//!
//!   start    SL       E0 10 32 (port<<4 | fans)     all ports first, then E0 10 34: ports not merged
//!            SL V2    E0 10 60 (port<<4 | fans)
//!            AL       E0 10 40 (channel+1) fans     two ports per channel: fan rings, then edges
//!            Infinity E0 10 60 (channel+1) fans     two ports per channel
//!   colours           E0 30+port, 3 bytes per LED
//!   commit            E0 10+port mode speed direction brightness
//!   apply    Strimer  E0 2C 0F FF                   once, for all of its 12 ports
//!
//! Modes: 01 one colour, 02 breathing, 05 rainbow (28 on the AL, sent to the fan rings only and
//! shown on the edges too). Speed: 02 slowest, 00 medium. Brightness: 00, 01, 02, 03 for 100, 75,
//! 50, 25 %. Off is black.
//!
//! The same report also sets the fans, so `allowed` lets only the lines above through. Not among
//! them: E0 20-23 (fan speed), E0 50, and E0 10 with 30/31/33/41/42/43/61/62/63 (fans or lights on
//! the motherboard's signal, merging). E0 10 40 is a start on the AL, but hands a Strimer to the
//! motherboard.
//!
//! The SL and the AL were also sold with older firmware under the same product ids, which takes USB
//! control transfers instead of these reports. The product string ends with the version, and as in
//! OpenRGB only the one known to take reports is accepted: v1.8 on the SL, v1.7 on the AL.
//!
//! The hubs cannot be asked for their fan count. The start packet therefore always names the most
//! fans a channel takes: Lian Li's program too sends a fixed count until told otherwise, OpenRGB
//! always sends 4 to the Infinity, and unifand's author found 6 safe on shorter chains of an SL V2.
//! Colours past the last fan reach nothing; a count too small would leave fans dark. A rainbow may
//! be spread over the missing fans too.
//!
//! Lian Li limits white to 60 % (99 99 99). As OpenRGB does on two of the hubs, every colour is
//! scaled to that sum of R+G+B, here on all models.
//!
//! The hubs forget the look without power (FanControl.LianLi, checked on an SL-Infinity).
//!
//! Facts from OpenRGB (GPL-2.0+, the SL files GPL-2.0-only; Controllers/LianLiController), liquidctl
//! (GPL-3.0+; docs/developer/protocol/lianli_uni.md), SignalRGB's plugins (no licence), unifand
//! (MIT; github.com/CharlieSu/unifand, used on an SL V2) and FanControl.LianLi (MIT;
//! github.com/lewisgibson/FanControl.LianLi); implemented here from those facts, no code copied.
use std::time::Duration;

use super::{Driver, Effect, Kind, Look, Shown, Target, hue_color, key_of};
use crate::hid::{self, HidColl, HidDev};

pub(super) const DRIVER: Driver = Driver {
    find,
    show,
    holds: |_| true,
    again: Some(|target, look| show(target, look, true)),
    blind: |_| false,
    dims: |_| false,
    open: None,
};

const VID: u16 = 0x0CF2;
const REPORT: u8 = 0xE0;
const STATIC: u8 = 0x01;
const BREATHING: u8 = 0x02;
const SLOWEST: u8 = 0x02;
const MEDIUM: u8 = 0x00;
/// The most R+G+B of one LED: that of 99 99 99.
const LIMIT: u32 = 3 * 0x99;
/// The hubs lose packets sent without a pause. This is OpenRGB's; others leave 10 to 20 ms, but the
/// 24 packets of an AL, each as long as the longest, would then take well over 300 ms.
const PAUSE: Duration = Duration::from_millis(5);
const SPLIT: [u8; 3] = [REPORT, 0x10, 0x34];
const APPLY: [u8; 4] = [REPORT, 0x2C, 0x0F, 0xFF];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Model {
    Sl,
    SlV2,
    Al,
    Infinity,
    Strimer,
}

/// Not the AL V2 (A104), whose packets the sources disagree on, nor the first hub (7750), which
/// does not take HID reports.
const PRODUCTS: &[(u16, Model, &str)] = &[
    (0xA100, Model::Sl, "Uni Hub SL"),
    (0xA101, Model::Al, "Uni Hub AL"),
    (0xA102, Model::Infinity, "Uni Hub SL-Infinity"),
    (0xA103, Model::SlV2, "Uni Hub SL V2"),
    (0xA105, Model::SlV2, "Uni Hub SL V2"),
    (0xA200, Model::Strimer, "Strimer L-Connect"),
];

fn product(pid: u16) -> Option<(Model, &'static str)> {
    PRODUCTS.iter().find(|(id, ..)| *id == pid).map(|&(_, model, name)| (model, name))
}

impl Model {
    fn ports(self) -> u8 {
        match self {
            Model::Sl | Model::SlV2 => 4,
            Model::Al | Model::Infinity => 8,
            Model::Strimer => 12,
        }
    }

    /// LEDs of a port with the most fans.
    fn leds(self, port: u8) -> usize {
        match self {
            Model::Sl | Model::Infinity => 4 * 16,
            Model::SlV2 => 6 * 16,
            Model::Al => 4 * if port.is_multiple_of(2) { 8 } else { 12 },
            Model::Strimer => {
                if port < 6 {
                    20
                } else {
                    27
                }
            }
        }
    }

    fn rainbow(self) -> u8 {
        if self == Model::Al { 0x28 } else { 0x05 }
    }

    /// The firmware that takes these packets, where others of the same product id do not.
    fn firmware(self) -> Option<&'static str> {
        match self {
            Model::Sl => Some("v1.8"),
            Model::Al => Some("v1.7"),
            _ => None,
        }
    }

    /// The length of the longest packet.
    fn longest(self) -> usize {
        2 + 3 * (0..self.ports()).map(|port| self.leds(port)).max().unwrap_or(0)
    }
}

/// The last gate before the device: only the packets in the header, each at its exact length.
fn allowed(model: Model, packet: &[u8]) -> bool {
    let [REPORT, command, rest @ ..] = packet else { return false };
    let port = command & 0x0F;
    match (command & 0xF0, rest) {
        (0x10, [mode, speed, direction, brightness]) => {
            port < model.ports()
                && [STATIC, BREATHING, model.rainbow()].contains(mode)
                && [SLOWEST, MEDIUM].contains(speed)
                && *direction <= 1
                && *brightness <= 3
        }
        (0x10, _) if port == 0 => match (model, rest) {
            (Model::Sl, [0x32, fans]) => matches!(fans, 0x04 | 0x14 | 0x24 | 0x34),
            (Model::Sl, [0x34]) => true,
            (Model::SlV2, [0x60, fans]) => matches!(fans, 0x06 | 0x16 | 0x26 | 0x36),
            (Model::Al, [0x40, 1..=4, 4]) | (Model::Infinity, [0x60, 1..=4, 4]) => true,
            _ => false,
        },
        (0x30, colors) => {
            port < model.ports()
                && colors.len() == 3 * model.leds(port)
                && colors.as_chunks::<3>().0.iter().all(|led| led.iter().map(|&c| u32::from(c)).sum::<u32>() <= LIMIT)
        }
        _ => model == Model::Strimer && packet == APPLY,
    }
}

/// The colour to send, with the brightness and the limit worked in.
fn limited(look: &Look) -> [u8; 3] {
    let sum: u32 = look.rgb().iter().map(|&c| u32::from(c)).sum();
    // By the full colour: otherwise the upper part of the brightness slider would change nothing.
    look.dimmed().map(|c| (u32::from(c) * LIMIT / sum.max(LIMIT)) as u8)
}

fn start(model: Model, port: u8) -> Option<Vec<u8>> {
    let packet = match model {
        Model::Sl => vec![REPORT, 0x10, 0x32, port << 4 | 4],
        Model::SlV2 => vec![REPORT, 0x10, 0x60, port << 4 | 6],
        Model::Al => vec![REPORT, 0x10, 0x40, port / 2 + 1, 4],
        Model::Infinity => vec![REPORT, 0x10, 0x60, port / 2 + 1, 4],
        Model::Strimer => return None,
    };
    Some(packet)
}

fn colors(model: Model, port: u8, [r, g, b]: [u8; 3]) -> Vec<u8> {
    let mut packet = vec![REPORT, 0x30 + port];
    packet.extend([r, b, g].repeat(model.leds(port)));
    packet
}

/// The colours Lian Li's program gives the Strimer's rainbow: six, once. OpenRGB sends none, but
/// after "off" that could leave a rainbow of black.
fn spectrum(port: u8) -> Vec<u8> {
    let mut packet = colors(Model::Strimer, port, [0; 3]);
    for (led, hue) in packet[2..].as_chunks_mut::<3>().0.iter_mut().zip((0..360).step_by(60)) {
        let [r, g, b] =
            limited(&Look { on: true, effect: Effect::Solid, color: hue_color(hue), brightness: 100, speed: 100, tinted: false });
        *led = [r, b, g];
    }
    packet
}

fn commit(model: Model, port: u8, look: &Look) -> Vec<u8> {
    let (mode, speed, brightness) = match look.effect {
        // Black in the plain mode, whatever the effect.
        _ if !look.on => (STATIC, SLOWEST, 0),
        Effect::Breathing => (BREATHING, MEDIUM, 0),
        // No colour to dim: the nearest of the four steps.
        Effect::Rainbow => (model.rainbow(), MEDIUM, 4 - ((look.brightness.min(100) + 12) / 25).clamp(1, 4)),
        _ => (STATIC, SLOWEST, 0),
    };
    // The Strimer counts the direction the other way round.
    vec![REPORT, 0x10 + port, mode, speed, u8::from(model == Model::Strimer), brightness]
}

/// Everything to send for `look`, in order.
fn packets(model: Model, look: &Look) -> Vec<Vec<u8>> {
    if look.on && look.effect == Effect::Device {
        return Vec::new();
    }
    let rainbow = look.on && look.effect == Effect::Rainbow;
    let color = if rainbow { [0; 3] } else { limited(look) };
    let mut list = Vec::new();
    if model == Model::Sl {
        list.extend((0..model.ports()).filter_map(|port| start(model, port)));
        list.push(SPLIT.to_vec());
    }
    for port in 0..model.ports() {
        // The AL's rainbow goes to the fan rings and shows on the edges by itself.
        if rainbow && model == Model::Al && port % 2 == 1 {
            continue;
        }
        if model != Model::Sl {
            list.extend(start(model, port));
        }
        list.push(if rainbow && model == Model::Strimer { spectrum(port) } else { colors(model, port, color) });
        list.push(commit(model, port, look));
    }
    if model == Model::Strimer {
        list.push(APPLY.to_vec());
    }
    list
}

/// "LianLi-UNI FAN-SL-v1.8" as "Lian Li UNI FAN SL": without the firmware version, so that an
/// update does not make it another light.
fn name_of(product: &str, model: &str) -> String {
    let version = |tail: &str| tail.starts_with(['v', 'V']) && tail.contains('.');
    let product = match product.trim().rsplit_once(['-', '_', ' ']) {
        Some((name, tail)) if version(tail) => name,
        _ => product.trim(),
    };
    let name = product.replace(['-', '_'], " ").replace("LianLi", "Lian Li");
    match name.trim() {
        "" => format!("Lian Li {model}"),
        name if name.to_lowercase().contains("lian li") => name.into(),
        name => format!("Lian Li {name}"),
    }
}

/// Whether the version at the end of the product string is one that takes these packets.
fn firmware_fits(model: Model, product: &str) -> bool {
    model.firmware().is_none_or(|known| product.trim().rsplit('-').next() == Some(known))
}

/// The collection that takes the lighting packets, whole ones only.
fn matches(c: &HidColl) -> Option<(Model, &'static str)> {
    let (model, name) = product(c.pid)?;
    let fits = c.vid == VID && c.iface == 1 && c.page() == 0xFF72 && c.usage() == 0xA1 && usize::from(c.out_len()) >= model.longest();
    fits.then_some((model, name))
}

/// There is no reply about the lights, only about the fans: the product string has to do. Only a
/// hub's own is read.
fn find(colls: &[HidColl]) -> Vec<Target> {
    colls
        .iter()
        .filter_map(|c| {
            let (model, fallback) = matches(c)?;
            let product = hid::product_string(c);
            if !firmware_fits(model, &product) {
                return None;
            }
            let name = name_of(&product, fallback);
            Some(Target {
                key: key_of(VID, &name),
                name,
                kind: Kind::Case,
                effects: vec![Effect::Solid, Effect::Breathing, Effect::Rainbow],
                coll: c.clone(),
                data: Vec::new(),
                current: None,
                level: None,
            })
        })
        .collect()
}

fn show(target: &Target, look: &Look, _settled: bool) -> Shown {
    let Some((model, _)) = matches(&target.coll) else { return Shown::Failed };
    let packets = packets(model, look);
    if packets.is_empty() {
        return Shown::Yes;
    }
    let Some(d) = HidDev::open(&target.coll) else { return Shown::Failed };
    for packet in packets {
        if !allowed(model, &packet) || !d.write_strict(&packet, 500) {
            return Shown::Failed;
        }
        std::thread::sleep(PAUSE);
    }
    Shown::Yes
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Look = Look { on: true, effect: Effect::Solid, color: 0x0000_00FF, brightness: 100, speed: 100, tinted: false };
    const WHITE: Look = Look { color: 0x00FF_FFFF, ..RED };
    const MODELS: [Model; 5] = [Model::Sl, Model::SlV2, Model::Al, Model::Infinity, Model::Strimer];

    fn red(command: u8, leds: usize) -> Vec<u8> {
        [vec![0xE0, command], [0xFF, 0, 0].repeat(leds)].concat()
    }

    #[test]
    fn sl_in_red() {
        let sent = packets(Model::Sl, &RED);
        assert_eq!(sent.len(), 4 + 1 + 4 * 2);
        assert_eq!(sent[0], [0xE0, 0x10, 0x32, 0x04]);
        assert_eq!(sent[3], [0xE0, 0x10, 0x32, 0x34]);
        assert_eq!(sent[4], [0xE0, 0x10, 0x34]);
        assert_eq!(sent[5], red(0x30, 64));
        assert_eq!(sent[6], [0xE0, 0x10, 0x01, 0x02, 0, 0]);
        assert_eq!(sent[12], [0xE0, 0x13, 0x01, 0x02, 0, 0]);
    }

    #[test]
    fn sl_v2_in_red() {
        let sent = packets(Model::SlV2, &RED);
        assert_eq!(sent.len(), 4 * 3);
        assert_eq!(sent[0], [0xE0, 0x10, 0x60, 0x06]);
        assert_eq!(sent[3], [0xE0, 0x10, 0x60, 0x16]);
        assert_eq!(sent[4], red(0x31, 96));
        assert_eq!(sent[5], [0xE0, 0x11, 0x01, 0x02, 0, 0]);
    }

    #[test]
    fn al_and_infinity_have_two_ports_per_channel() {
        let sent = packets(Model::Al, &RED);
        assert_eq!(sent.len(), 8 * 3);
        assert_eq!((&sent[0][..], &sent[3][..]), (&[0xE0, 0x10, 0x40, 1, 4][..], &[0xE0, 0x10, 0x40, 1, 4][..]));
        assert_eq!((&sent[1], &sent[4]), (&red(0x30, 32), &red(0x31, 48)));
        assert_eq!(sent[21], [0xE0, 0x10, 0x40, 4, 4]);
        assert_eq!(sent[23], [0xE0, 0x17, 0x01, 0x02, 0, 0]);
        let sent = packets(Model::Infinity, &RED);
        assert_eq!(sent.len(), 8 * 3);
        assert_eq!(sent[9], [0xE0, 0x10, 0x60, 2, 4]);
        assert_eq!(sent[10], red(0x33, 64));
        assert_eq!(sent[11], [0xE0, 0x13, 0x01, 0x02, 0, 0]);
    }

    #[test]
    fn strimer_in_red() {
        let sent = packets(Model::Strimer, &RED);
        assert_eq!(sent.len(), 12 * 2 + 1);
        assert_eq!(sent[0], red(0x30, 20));
        assert_eq!(sent[1], [0xE0, 0x10, 0x01, 0x02, 0x01, 0]);
        assert_eq!(sent[22], red(0x3B, 27));
        assert_eq!(sent[24], [0xE0, 0x2C, 0x0F, 0xFF]);
    }

    #[test]
    fn effects_and_off() {
        let breathing = Look { effect: Effect::Breathing, brightness: 50, ..RED };
        assert_eq!(packets(Model::SlV2, &breathing)[1][..5], [0xE0, 0x30, 0x80, 0, 0]);
        assert_eq!(packets(Model::SlV2, &breathing)[2], [0xE0, 0x10, 0x02, 0, 0, 0]);
        let rainbow = Look { effect: Effect::Rainbow, ..RED };
        assert_eq!(packets(Model::Infinity, &rainbow)[2], [0xE0, 0x10, 0x05, 0, 0, 0]);
        let al = packets(Model::Al, &rainbow);
        assert_eq!(al.len(), 4 * 3);
        assert_eq!((&al[2][..], &al[5][..]), (&[0xE0, 0x10, 0x28, 0, 0, 0][..], &[0xE0, 0x12, 0x28, 0, 0, 0][..]));
        let strimer = packets(Model::Strimer, &rainbow);
        assert_eq!(strimer.len(), 12 * 2 + 1);
        // Red, yellow (limited) and green, as R, B, G; dark after the sixth.
        assert_eq!(strimer[0][..11], [0xE0, 0x30, 0xFF, 0, 0, 0xE5, 0, 0xE5, 0, 0, 0xFF]);
        assert!(strimer[0].len() == 62 && strimer[0][20..].iter().all(|&c| c == 0));
        assert_eq!(strimer[1], [0xE0, 0x10, 0x05, 0, 1, 0]);
        let steps = [1, 25, 37, 38, 50, 75, 100].map(|brightness| commit(Model::Sl, 0, &Look { brightness, ..rainbow })[5]);
        assert_eq!(steps, [3, 3, 3, 2, 2, 1, 0]);
        // Off is black in the plain mode, whatever the effect.
        for effect in [Effect::Solid, Effect::Breathing, Effect::Rainbow, Effect::Device] {
            let off = packets(Model::Sl, &Look { on: false, effect, ..WHITE });
            assert!(off[5][2..].iter().all(|&c| c == 0));
            assert_eq!(off[6], [0xE0, 0x10, 0x01, 0x02, 0, 0]);
        }
        for model in MODELS {
            assert!(packets(model, &Look::UNTOUCHED).is_empty());
        }
    }

    #[test]
    fn bright_colours_are_limited() {
        assert_eq!(limited(&WHITE), [0x99, 0x99, 0x99]);
        assert_eq!(limited(&Look { color: 0x0000_FFFF, ..RED }), [0xE5, 0xE5, 0]);
        assert_eq!(limited(&RED), [0xFF, 0, 0]);
        // A near white too, and half the brightness is half the light.
        assert_eq!(limited(&Look { color: 0x00FE_FFFF, ..RED }), [0x99, 0x99, 0x98]);
        assert_eq!(limited(&Look { brightness: 50, ..WHITE }), [0x4C, 0x4C, 0x4C]);
        // Green and blue are swapped on the way.
        assert_eq!(colors(Model::Sl, 0, [1, 2, 3])[2..8], [1, 3, 2, 1, 3, 2]);
    }

    #[test]
    fn everything_built_is_allowed_and_fits() {
        for model in MODELS {
            for effect in [Effect::Solid, Effect::Breathing, Effect::Rainbow, Effect::Device] {
                for color in [0, 0x00FF_FFFF, 0x0000_FFFF, 0x00FF_00FF, 0x00FE_FFFF] {
                    for (on, brightness) in [(true, 1), (true, 60), (true, 100), (false, 100)] {
                        for packet in packets(model, &Look { on, effect, color, brightness, speed: 100, tinted: false }) {
                            assert!(allowed(model, &packet), "{model:?} {packet:02X?}");
                            assert!(packet.len() <= model.longest());
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn fan_and_sync_commands_are_refused() {
        for model in MODELS {
            // Fan speed, E0 50 (also on the Strimer), and the switches behind E0 10.
            for command in (0x20..=0x2F).chain([0x50, 0x60]) {
                for rest in [&[][..], &[0], &[0, 0x28], &[0, 0x28, 0], &[0, 0, 0, 0], &[1], &[0, 1]] {
                    assert!(!allowed(model, &[&[0xE0, command], rest].concat()));
                }
            }
            for switch in [0x30, 0x31, 0x33, 0x41, 0x42, 0x43, 0x61, 0x62, 0x63] {
                for rest in [&[][..], &[0], &[1], &[0x10], &[0x11], &[0x10, 0], &[1, 4], &[1, 0, 0], &[0, 1, 2, 3, 8]] {
                    assert!(!allowed(model, &[&[0xE0, 0x10, switch], rest].concat()));
                }
            }
            assert!(!allowed(model, &[]) && !allowed(model, &[0xE0]) && !allowed(model, &[0xE1, 0x10, 1, 2, 0, 0]));
            // An effect not offered, a port too many, cut colours, too much light.
            assert!(!allowed(model, &[0xE0, 0x10, 0x24, 0, 0, 0]));
            assert!(!allowed(model, &[0xE0, 0x10 + model.ports(), 1, 2, 0, 0]));
            assert!(!allowed(model, &red(0x30, model.leds(0))[1..]) && !allowed(model, &red(0x30, model.leds(0) - 1)));
            assert!(!allowed(model, &[vec![0xE0, 0x30], vec![0xFF; 3 * model.leds(0)]].concat()));
        }
        // The start packet of one model is another command on the next.
        for (model, start) in [
            (Model::Strimer, &[0xE0, 0x10, 0x40, 1][..]),
            (Model::Strimer, &[0xE0, 0x10, 0x40, 1, 4]),
            (Model::Sl, &[0xE0, 0x10, 0x60, 0x04]),
            (Model::Al, &[0xE0, 0x10, 0x32, 0x04]),
            (Model::SlV2, &[0xE0, 0x10, 0x60, 1, 4]),
            (Model::Infinity, &[0xE0, 0x10, 0x60, 0x16]),
            (Model::Sl, &[0xE0, 0x2C, 0x0F, 0xFF]),
        ] {
            assert!(!allowed(model, start), "{model:?} {start:02X?}");
        }
    }

    #[test]
    fn only_the_lighting_collection_is_taken() {
        let hub = HidColl { vid: VID, pid: 0xA103, iface: 1, usage_page: 0xFF72, usage_id: 0xA1, output_len: 353, ..Default::default() };
        assert_eq!(matches(&hub).map(|(model, _)| model), Some(Model::SlV2));
        for other in [
            HidColl { vid: 0x0416, ..hub.clone() },
            HidColl { iface: 0, ..hub.clone() },
            HidColl { usage_page: 0xFF00, ..hub.clone() },
            HidColl { usage_id: 0xA2, ..hub.clone() },
            // Too short for the colours of six fans.
            HidColl { output_len: 65, ..hub.clone() },
        ] {
            assert_eq!(matches(&other), None);
        }
        // The first hub, the AL V2 and the coolers are not ours.
        for pid in [0x7750, 0xA104, 0x7373, 0x7371] {
            assert_eq!(matches(&HidColl { pid, ..hub.clone() }), None);
        }
        assert_eq!(MODELS.map(Model::longest), [194, 290, 146, 194, 83]);
        let mut pids: Vec<u16> = PRODUCTS.iter().map(|(pid, ..)| *pid).collect();
        pids.sort_unstable();
        pids.dedup();
        assert_eq!(pids.len(), 6);
    }

    #[test]
    fn older_firmware_is_left_alone() {
        assert!(firmware_fits(Model::Sl, "LianLi-UNI FAN-SL-v1.8  "));
        assert!(firmware_fits(Model::Al, "LianLi-UNI FAN-AL-v1.7"));
        for (model, product) in [
            (Model::Sl, "LianLi-UNI FAN-SL-v1.2"),
            (Model::Sl, "LianLi-UNI FAN-SL-v1.7"),
            (Model::Al, "LianLi-UNI FAN-AL-v1.0"),
            (Model::Al, "LianLi-UNI FAN-AL-v1.8"),
            (Model::Al, "LianLi-UNI FAN-AL"),
        ] {
            assert!(!firmware_fits(model, product), "{product}");
        }
        for unknown in ["", "-", "v", "\u{FFFD}\u{FFFD}"] {
            assert!(!firmware_fits(Model::Sl, unknown) && !firmware_fits(Model::Al, unknown));
            // The others have one protocol under their product id.
            assert!([Model::SlV2, Model::Infinity, Model::Strimer].iter().all(|&model| firmware_fits(model, unknown)));
        }
    }

    #[test]
    fn names_without_the_firmware_version() {
        assert_eq!(name_of("LianLi-UNI FAN-SL-v1.8  ", "x"), "Lian Li UNI FAN SL");
        assert_eq!(name_of("LianLi-UNI FAN-SL-V2", "x"), "Lian Li UNI FAN SL V2");
        assert_eq!(name_of("Strimer", "x"), "Lian Li Strimer");
        for empty in ["", "  ", "-", "-v1.8"] {
            assert_eq!(name_of(empty, "Uni Hub AL"), "Lian Li Uni Hub AL");
        }
    }
}
