//! Three small families of lights. Not tested on hardware.
//!
//! **Razer standard matrix**: the older Chroma devices, class 03 of the 90-byte protocol in
//! `crate::drivers::razer`.
//!
//!   03 83  [00 LED 00]                    brightness, the only read: the reply repeats the LED
//!   03 03  [00 LED level]                 brightness, 0-FF
//!   03 0A  [effect]                       the whole device: [06 R G B] one colour,
//!                                         [03 01 R G B 00 00 00] breathing, [04] spectrum
//!
//! LED 05 is the backlight, 04 the logo, 01 the scroll wheel; 00 in front of it is the volatile
//! slot (01, the saved one, is never written). 03 0A names no slot, and no source says whether its
//! effect outlasts the power: so it is written only after the user let go of the slider, and never
//! again by itself. Off is brightness 0; the "none" effect is left out, as in `super::razer`.
//! The Naga Chroma and Hex V2 also take effects per region (03 0D), but the only known use of that
//! writes the saved slot, so they get 03 0A like the others.
//!
//! **Razer Kraken V3** headsets: output report 40.
//!
//!   40 01 00 0F 08                        show the colours sent (they start with a wave)
//!   40 01 00 0F 03                        wave
//!   40 01 01 00 01 01 R G B               breathing (HyperSense only)
//!   40 02 00 00 level                     brightness, 0-FF
//!   40 03 00 R G B [R G B ...]            the colour of each LED
//!
//! **HyperX Pulsefire Dart**: output report 00.
//!
//!   00 D2 LED mode 08 R G B R G B level speed
//!         LED   00 logo, 10 scroll wheel, 20 both
//!         mode  00 one colour, 12 spectrum, 20 breathing
//!         level 00-64; speed 64 (slow) - 00 (fast), 00 for one colour
//!   Never sent: 00 DE (saves to the mouse), 00 D3 (DPI).
//!
//! Neither of the last two has a known read: they are told by ids, interface, usage and length.
//!
//! Facts from OpenRazer (GPL-2.0+, driver/razerchromacommon.c, razerkbd_driver.c,
//! razermouse_driver.c, razeraccessory_driver.c), OpenRGB (GPL-2.0+, RazerController.cpp,
//! RazerKrakenV3Controller.cpp, HyperXPulsefireDartController.cpp) and, for the Dart's one colour,
//! the SignalRGB plugins (no licence file); implemented here from those facts.
use super::{Driver, Effect, Kind, Look, Shown, Target, key_of};
use crate::device::DeviceKind;
use crate::drivers::razer::{self, Answer};
use crate::hid::{self, HidColl, HidDev};
use crate::util::sleep_ms;

pub(super) const MATRIX: Driver = Driver {
    find: find_matrix,
    show: show_matrix,
    holds: |_| true,
    again: Some(show_matrix_level),
    blind: |_| false,
    dims: |target| target.coll.pid != MAMBA_WIRELESS,
    open: None,
};
pub(super) const KRAKEN: Driver = Driver {
    find: find_kraken,
    show: show_kraken,
    holds: |_| true,
    again: Some(|target, look| show_kraken(target, look, true)),
    blind: |_| false,
    dims: |_| true,
    open: None,
};
pub(super) const DART: Driver = Driver {
    find: find_dart,
    show: show_dart,
    holds: |_| true,
    again: Some(|target, look| show_dart(target, look, true)),
    blind: |target| matches!(target.coll.pid, 0x16E1 | 0x068E),
    dims: |_| false,
    open: None,
};

const RAZER: u16 = 0x1532;

fn target(c: &HidColl, model: &str, kind: DeviceKind, effects: Vec<Effect>, data: Vec<u8>) -> Target {
    let product = hid::product_string(c);
    let name = if product.is_empty() { model.to_string() } else { razer::clean_name(product) };
    Target { key: key_of(c.vid, &name), name, kind: Kind::Device(kind), effects, coll: c.clone(), data, current: None, level: None }
}

fn add(found: &mut Vec<Target>, target: Target) {
    if !found.iter().any(|other| other.key == target.key) {
        found.push(target);
    }
}

// ---- Razer standard matrix ---------------------------------------------------------------------

const MATRIX_MODELS: &[(u16, &str, DeviceKind)] = &[
    (0x0203, "Razer BlackWidow Chroma", DeviceKind::Keyboard),
    (0x0204, "Razer DeathStalker Chroma", DeviceKind::Keyboard),
    (0x0207, "Razer Orbweaver Chroma", DeviceKind::Keyboard),
    (0x0209, "Razer BlackWidow Chroma Tournament Edition", DeviceKind::Keyboard),
    (0x0211, "Razer BlackWidow Chroma Overwatch", DeviceKind::Keyboard),
    (0x0216, "Razer BlackWidow X Chroma", DeviceKind::Keyboard),
    (0x021A, "Razer BlackWidow X Chroma Tournament Edition", DeviceKind::Keyboard),
    (0x0221, "Razer BlackWidow Chroma V2", DeviceKind::Keyboard),
    (0x0044, "Razer Mamba (2015)", DeviceKind::Mouse),
    (MAMBA_WIRELESS, "Razer Mamba (2015)", DeviceKind::Mouse),
    (0x0046, "Razer Mamba Tournament Edition", DeviceKind::Mouse),
    (0x004C, "Razer Diamondback Chroma", DeviceKind::Mouse),
    (0x0050, "Razer Naga Hex V2", DeviceKind::Mouse),
    (0x0053, "Razer Naga Chroma", DeviceKind::Mouse),
    (0x0C00, "Razer Firefly", DeviceKind::Other),
];
/// The brightness command of this one belongs to its dock: only the colour can be dimmed.
const MAMBA_WIRELESS: u16 = 0x0045;
/// Mice with a brightness per region.
const BY_REGION: &[u16] = &[0x0050, 0x0053];
/// Models that take effects under transaction id 3F, also if they answer reads under FF. Breathing
/// goes out under 3F on every model: no source sends it to the mice under FF.
const EFFECTS_3F: &[u16] = &[0x0207, 0x0221, 0x0C00, 0x0050, 0x0053];

const BACKLIGHT: u8 = 5;
const LOGO: u8 = 4;
const WHEEL: u8 = 1;

/// The last gate before the device: only the commands above, never the saved slot.
fn matrix_allowed(id: u8, args: &[u8]) -> bool {
    matches!(
        (id, args),
        (0x83, [0, WHEEL | LOGO | BACKLIGHT, 0])
            | (0x03, [0, WHEEL | LOGO | BACKLIGHT, _])
            | (0x0A, [6, _, _, _] | [4] | [3, 1, _, _, _, 0, 0, 0])
    )
}

fn matrix_ask(d: &HidDev, tid: u8, id: u8, args: &[u8]) -> (Answer, Vec<u8>) {
    if !matrix_allowed(id, args) {
        return (Answer::No, vec![]);
    }
    razer::lighting(d, tid, 0x03, id, args.len() as u8, args)
}

fn is_brightness_of(led: u8, reply: &[u8]) -> bool {
    matches!(reply, [_, about, _, ..] if *about == led)
}

fn has_led(d: &HidDev, tid: u8, led: u8) -> bool {
    let (answer, reply) = matrix_ask(d, tid, 0x83, &[0, led, 0]);
    answer == Answer::Ok && is_brightness_of(led, &reply)
}

fn find_matrix(colls: &[HidColl]) -> Vec<Target> {
    let mut found = Vec::new();
    for c in colls.iter().filter(|c| c.vid == RAZER && c.feat_len() == 91) {
        let Some(&(pid, model, kind)) = MATRIX_MODELS.iter().find(|(pid, ..)| *pid == c.pid) else { continue };
        let Some(d) = HidDev::open_feature_only(c) else { continue };
        let Some(tid) = [0xFF, 0x3F].into_iter().find(|&tid| has_led(&d, tid, BACKLIGHT)) else { continue };
        let mut data = vec![tid, BACKLIGHT];
        if BY_REGION.contains(&pid) {
            data.extend([LOGO, WHEEL].into_iter().filter(|&led| has_led(&d, tid, led)));
        }
        let mut effects = vec![Effect::Solid, Effect::Breathing];
        // Without a brightness a rainbow would ignore the slider.
        if pid != MAMBA_WIRELESS {
            effects.push(Effect::Rainbow);
        }
        add(&mut found, target(c, model, kind, effects, data));
    }
    found
}

fn matrix_effect(effect: Effect, [r, g, b]: [u8; 3]) -> Option<Vec<u8>> {
    match effect {
        Effect::Solid => Some(vec![6, r, g, b]),
        Effect::Breathing => Some(vec![3, 1, r, g, b, 0, 0, 0]),
        Effect::Rainbow => Some(vec![4]),
        _ => None,
    }
}

/// What to send for `look`: transaction id, command and arguments.
fn matrix_writes(pid: u16, tid: u8, leds: &[u8], look: &Look) -> Vec<(u8, u8, Vec<u8>)> {
    let effect_tid = if EFFECTS_3F.contains(&pid) || (look.on && look.effect == Effect::Breathing) { 0x3F } else { tid };
    if pid == MAMBA_WIRELESS {
        // Off is black.
        let effect = matrix_effect(if look.on { look.effect } else { Effect::Solid }, look.dimmed());
        return effect.map(|args| (effect_tid, 0x0A, args)).into_iter().collect();
    }
    let effect = if look.on { matrix_effect(look.effect, look.rgb()) } else { None };
    let brightness = leds.iter().map(|&led| (tid, 0x03, vec![0, led, look.level(255)]));
    effect.map(|args| (effect_tid, 0x0A, args)).into_iter().chain(brightness).collect()
}

fn show_matrix(target: &Target, look: &Look, settled: bool) -> Shown {
    if !settled {
        return Shown::Yes;
    }
    let Some((&tid, leds)) = target.data.split_first() else { return Shown::Failed };
    let Some(d) = HidDev::open_feature_only(&target.coll) else { return Shown::Failed };
    for (tid, id, args) in matrix_writes(target.coll.pid, tid, leds, look) {
        match matrix_ask(&d, tid, id, &args).0 {
            Answer::Ok => {}
            Answer::Asleep => return Shown::Asleep,
            // Each command without an answer costs a third of a second: one is enough.
            Answer::No => return Shown::Failed,
        }
    }
    Shown::Yes
}

/// Only the brightness is surely lost without power, and off is one: nothing that might be saved is
/// written without the user.
fn show_matrix_level(target: &Target, look: &Look) -> Shown {
    if target.coll.pid == MAMBA_WIRELESS {
        return Shown::Yes;
    }
    // A look that is on writes its effect too, "Device" none.
    show_matrix(target, &Look { effect: Effect::Device, ..*look }, true)
}

// ---- Razer Kraken V3 ---------------------------------------------------------------------------

/// With the number of LEDs. 0560 (Kraken Kitty V2) is left out: OpenRazer drives it by writing to
/// its memory instead.
const KRAKENS: &[(u16, &str, u8)] = &[
    (KRAKEN_HYPERSENSE, "Razer Kraken V3 HyperSense", 1),
    (0x0537, "Razer Kraken V3 X", 1),
    (0x0549, "Razer Kraken V3", 1),
    (0x0554, "Razer Kraken Kitty V2 Pro", 4),
];
/// The only one with a breathing of its own.
const KRAKEN_HYPERSENSE: u16 = 0x0533;

/// The last gate before the device: only the packets above.
fn kraken_allowed(packet: &[u8]) -> bool {
    match packet {
        [0x40, 1, 0, 0x0F, 3 | 8] | [0x40, 1, 1, 0, 1, 1, _, _, _] | [0x40, 2, 0, 0, _] => true,
        [0x40, 3, 0, colors @ ..] => matches!(colors.len(), 3 | 12),
        _ => false,
    }
}

/// The headset's lighting collection. The sources give no exact report length: it has to take the
/// longest packet, a breathing or the colours of four LEDs.
fn is_kraken(c: &HidColl, leds: u8) -> bool {
    let longest = if leds > 1 { 15 } else { 9 };
    c.vid == RAZER && c.iface == 3 && (c.page(), c.usage()) == (0x0C, 0x01) && c.out_len() >= longest
}

fn find_kraken(colls: &[HidColl]) -> Vec<Target> {
    let mut found = Vec::new();
    for c in colls {
        let Some(&(pid, model, leds)) = KRAKENS.iter().find(|(pid, _, leds)| *pid == c.pid && is_kraken(c, *leds)) else { continue };
        let effects = if pid == KRAKEN_HYPERSENSE {
            vec![Effect::Solid, Effect::Breathing, Effect::Rainbow]
        } else {
            vec![Effect::Solid, Effect::Rainbow]
        };
        add(&mut found, target(c, model, DeviceKind::Headset, effects, vec![leds]));
    }
    found
}

fn kraken_packets(leds: u8, look: &Look) -> Vec<Vec<u8>> {
    let [r, g, b] = look.rgb();
    let brightness = vec![0x40, 2, 0, 0, look.level(255)];
    if !look.on {
        return vec![brightness];
    }
    match look.effect {
        Effect::Solid => {
            let colors = [&[0x40, 3, 0][..], &[r, g, b].repeat(leds.into())].concat();
            vec![vec![0x40, 1, 0, 0x0F, 8], brightness, colors]
        }
        Effect::Breathing => vec![vec![0x40, 1, 1, 0, 1, 1, r, g, b], brightness],
        Effect::Rainbow => vec![vec![0x40, 1, 0, 0x0F, 3], brightness],
        _ => vec![brightness],
    }
}

fn show_kraken(target: &Target, look: &Look, _settled: bool) -> Shown {
    let leds = target.data.first().copied().unwrap_or(1);
    send(&target.coll, &kraken_packets(leds, look), kraken_allowed)
}

// ---- HyperX Pulsefire Dart ---------------------------------------------------------------------

/// Vendor, product, interface and usage page. The cable comes first, for a mouse
/// plugged in next to its receiver.
const DARTS: &[(u16, u16, i32, u16)] =
    &[(0x0951, 0x16E2, 1, 0xFF13), (0x03F0, 0x088E, 1, 0xFF13), (0x0951, 0x16E1, 2, 0xFF00), (0x03F0, 0x068E, 2, 0xFF00)];

/// The last gate before the device: only the packet above.
fn dart_allowed(packet: &[u8]) -> bool {
    matches!(packet, [0, 0xD2, 0 | 0x10 | 0x20, 0 | 0x12 | 0x20, 8, _, _, _, _, _, _, 0..=0x64, 0 | 0x32])
}

fn find_dart(colls: &[HidColl]) -> Vec<Target> {
    let mut found = Vec::new();
    for &dart in DARTS {
        for c in colls.iter().filter(|c| (c.vid, c.pid, c.iface, c.page()) == dart && c.out_len() == 65) {
            let effects = vec![Effect::Solid, Effect::Breathing, Effect::Rainbow];
            add(&mut found, target(c, "HyperX Pulsefire Dart", DeviceKind::Mouse, effects, Vec::new()));
        }
    }
    found
}

fn dart_packets(look: &Look) -> Vec<Vec<u8>> {
    let (leds, mode, speed): (&[u8], u8, u8) = match look.effect {
        _ if !look.on => (&[0, 0x10], 0, 0),
        Effect::Solid => (&[0, 0x10], 0, 0),
        Effect::Breathing => (&[0, 0x10], 0x20, 0x32),
        Effect::Rainbow => (&[0x20], 0x12, 0x32),
        // Every packet carries a colour: there is no way to give the light back.
        _ => (&[], 0, 0),
    };
    let [r, g, b] = look.rgb();
    leds.iter().map(|&led| vec![0, 0xD2, led, mode, 8, r, g, b, r, g, b, look.level(100), speed]).collect()
}

fn show_dart(target: &Target, look: &Look, _settled: bool) -> Shown {
    send(&target.coll, &dart_packets(look), dart_allowed)
}

/// Writes output reports up to the first that fails.
fn send(c: &HidColl, packets: &[Vec<u8>], allowed: fn(&[u8]) -> bool) -> Shown {
    let Some(d) = HidDev::open(c) else { return Shown::Failed };
    let sent = packets.iter().all(|packet| {
        let sent = allowed(packet) && d.write_strict(packet, 100);
        sleep_ms(2); // the Dart wants a pause after each packet
        sent
    });
    if sent { Shown::Yes } else { Shown::Failed }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Look = Look { on: true, effect: Effect::Solid, color: 0x0000_00FF, brightness: 100, speed: 100, tinted: false };
    const OFF: Look = Look { on: false, ..RED };
    const BREATHING: Look = Look { effect: Effect::Breathing, color: 0x0056_3412, brightness: 50, ..RED };
    const RAINBOW: Look = Look { effect: Effect::Rainbow, ..RED };

    /// Every look a driver can be asked for.
    fn looks() -> Vec<Look> {
        let mut looks = Vec::new();
        for effect in [Effect::Solid, Effect::Breathing, Effect::Rainbow, Effect::Device] {
            for color in [0, 0x00FF_FFFF, 0x0056_3412] {
                for brightness in [1, 50, 100] {
                    looks.extend([true, false].map(|on| Look { on, effect, color, brightness, speed: 100, tinted: false }));
                }
            }
        }
        looks
    }

    #[test]
    fn matrix_of_one_piece() {
        assert_eq!(matrix_writes(0x0203, 0xFF, &[5], &RED), [(0xFF, 0x0A, vec![6, 0xFF, 0, 0]), (0xFF, 0x03, vec![0, 5, 0xFF])]);
        assert_eq!(
            matrix_writes(0x0203, 0x3F, &[5], &BREATHING),
            [(0x3F, 0x0A, vec![3, 1, 0x12, 0x34, 0x56, 0, 0, 0]), (0x3F, 0x03, vec![0, 5, 0x80])]
        );
        // Breathing always under 3F; the brightness under the id that answered.
        assert_eq!(matrix_writes(0x0044, 0xFF, &[5], &BREATHING).iter().map(|w| w.0).collect::<Vec<_>>(), [0x3F, 0xFF]);
        assert_eq!(matrix_writes(0x0203, 0xFF, &[5], &RAINBOW)[0], (0xFF, 0x0A, vec![4]));
        assert_eq!(matrix_writes(0x0203, 0xFF, &[5], &OFF), [(0xFF, 0x03, vec![0, 5, 0])]);
        // Effects under an id of their own; the brightness under the one that answered.
        assert_eq!(matrix_writes(0x0C00, 0xFF, &[5], &RED), [(0x3F, 0x0A, vec![6, 0xFF, 0, 0]), (0xFF, 0x03, vec![0, 5, 0xFF])]);
    }

    #[test]
    fn matrix_brightness_by_region() {
        assert_eq!(
            matrix_writes(0x0053, 0xFF, &[5, 4], &RED),
            [(0x3F, 0x0A, vec![6, 0xFF, 0, 0]), (0xFF, 0x03, vec![0, 5, 0xFF]), (0xFF, 0x03, vec![0, 4, 0xFF])]
        );
        assert_eq!(matrix_writes(0x0050, 0x3F, &[5, 1], &OFF), [(0x3F, 0x03, vec![0, 5, 0]), (0x3F, 0x03, vec![0, 1, 0])]);
    }

    #[test]
    fn an_untouched_matrix_gets_no_colour() {
        for &(pid, ..) in MATRIX_MODELS {
            let writes = matrix_writes(pid, 0xFF, &[5], &Look::UNTOUCHED);
            assert!(writes.iter().all(|(_, id, _)| *id == 0x03), "{pid:04X}");
        }
    }

    #[test]
    fn a_mamba_on_its_dock_only_gets_colours() {
        let dim = Look { brightness: 50, ..RED };
        assert_eq!(matrix_writes(MAMBA_WIRELESS, 0xFF, &[5], &dim), [(0xFF, 0x0A, vec![6, 0x80, 0, 0])]);
        for effect in [Effect::Solid, Effect::Breathing, Effect::Device] {
            assert_eq!(matrix_writes(MAMBA_WIRELESS, 0xFF, &[5], &Look { effect, ..OFF }), [(0xFF, 0x0A, vec![6, 0, 0, 0])]);
        }
        for look in looks() {
            assert!(matrix_writes(MAMBA_WIRELESS, 0xFF, &[5], &look).iter().all(|(_, id, _)| *id == 0x0A));
        }
    }

    #[test]
    fn a_dragged_slider_does_not_reach_the_matrix() {
        // No collection and no data: anything but the early return fails.
        let coll = HidColl::default();
        let target = Target {
            key: String::new(),
            name: String::new(),
            kind: Kind::Case,
            effects: vec![],
            coll,
            data: vec![],
            current: None,
            level: None,
        };
        assert_eq!((show_matrix(&target, &RED, false), show_matrix(&target, &RED, true)), (Shown::Yes, Shown::Failed));
    }

    #[test]
    fn matrix_replies() {
        assert!(is_brightness_of(5, &[0, 5, 0x80, 0]));
        assert!(!is_brightness_of(5, &[0, 4, 0x80, 0]));
        assert!(!is_brightness_of(5, &[0; 80]));
        assert!(!is_brightness_of(5, &[0xFF; 80]));
        assert!(!is_brightness_of(5, &[0, 5]));
        assert!(!is_brightness_of(5, &[]));
    }

    #[test]
    fn matrix_gate() {
        for &(pid, ..) in MATRIX_MODELS {
            for look in looks() {
                assert!(matrix_writes(pid, 0xFF, &[5, 4, 1], &look).iter().all(|(_, id, args)| matrix_allowed(*id, args)));
            }
        }
        assert!(matrix_allowed(0x83, &[0, 5, 0]));
        for (id, args) in [
            (0x03, &[1, 5, 0x80][..]),         // saved
            (0x0D, &[1, 5, 6, 0xFF, 0, 0]),    // saved, by region
            (0x0D, &[0, 5, 6, 0xFF, 0, 0]),    // by region
            (0x03, &[0, 8, 0]),                // the game mode LED
            (0x03, &[0, 5]),                   // too short
            (0x0A, &[0]),                      // none
            (0x0A, &[5, 0]),                   // streamed colours
            (0x0A, &[6, 0xFF, 0, 0, 0]),       // too long
            (0x00, &[0, 5, 1]),                // LED state
            (0x01, &[0, 5, 0xFF, 0, 0]),       // LED colour
            (0x02, &[0, 5, 0]),                // LED effect
            (0x0B, &[0xFF, 0, 0, 0, 0, 0, 0]), // streamed colours
            (0x0A, &[]),
        ] {
            assert!(!matrix_allowed(id, args), "{id:02X} {args:02X?}");
        }
    }

    #[test]
    fn kraken_looks() {
        assert_eq!(kraken_packets(1, &RED), [vec![0x40, 1, 0, 0x0F, 8], vec![0x40, 2, 0, 0, 0xFF], vec![0x40, 3, 0, 0xFF, 0, 0]]);
        let kitty = kraken_packets(4, &RED);
        assert_eq!(kitty[2], [0x40, 3, 0, 0xFF, 0, 0, 0xFF, 0, 0, 0xFF, 0, 0, 0xFF, 0, 0]);
        assert_eq!(kraken_packets(1, &BREATHING), [vec![0x40, 1, 1, 0, 1, 1, 0x12, 0x34, 0x56], vec![0x40, 2, 0, 0, 0x80]]);
        assert_eq!(kraken_packets(1, &RAINBOW), [vec![0x40, 1, 0, 0x0F, 3], vec![0x40, 2, 0, 0, 0xFF]]);
        assert_eq!(kraken_packets(4, &OFF), [[0x40, 2, 0, 0, 0]]);
        assert_eq!(kraken_packets(4, &Look::UNTOUCHED), [[0x40, 2, 0, 0, 0xFF]]);
    }

    #[test]
    fn kraken_gate() {
        for look in looks() {
            for &(_, _, leds) in KRAKENS {
                assert!(kraken_packets(leds, &look).iter().all(|packet| kraken_allowed(packet)));
            }
        }
        for packet in [
            &[0x04, 0x40, 1, 0x17, 0x2D, 1][..], // memory write of the older Krakens
            &[0x04, 0x20, 2, 0, 0x30],           // memory read
            &[0x40, 1, 0, 0x0F, 0],              // an unknown mode
            &[0x40, 4, 0, 0, 0],                 // an unknown command
            &[0x40, 3, 0, 0xFF, 0],              // half a colour
            &[0x40, 2, 0, 0, 0xFF, 0],           // too long
            &[0x40],
            &[],
        ] {
            assert!(!kraken_allowed(packet), "{packet:02X?}");
        }
    }

    #[test]
    fn krakens_are_told_by_their_collection() {
        let c = HidColl { vid: RAZER, pid: 0x0549, iface: 3, usage_page: 0x0C, usage_id: 1, output_len: 37, ..Default::default() };
        assert!(is_kraken(&c, 1) && is_kraken(&c, 4));
        let short = HidColl { output_len: 13, ..c.clone() };
        assert!(is_kraken(&short, 1) && !is_kraken(&short, 4));
        for other in [
            HidColl { iface: 0, ..c.clone() },
            HidColl { usage_page: 0x0B, ..c.clone() },
            HidColl { output_len: 8, ..c.clone() },
            HidColl { vid: 0x0951, ..c },
        ] {
            assert!(!is_kraken(&other, 1));
        }
    }

    #[test]
    fn dart_looks() {
        assert_eq!(
            dart_packets(&RED),
            [[0, 0xD2, 0, 0, 8, 0xFF, 0, 0, 0xFF, 0, 0, 0x64, 0], [0, 0xD2, 0x10, 0, 8, 0xFF, 0, 0, 0xFF, 0, 0, 0x64, 0]]
        );
        assert_eq!(dart_packets(&BREATHING)[1], [0, 0xD2, 0x10, 0x20, 8, 0x12, 0x34, 0x56, 0x12, 0x34, 0x56, 0x32, 0x32]);
        assert_eq!(dart_packets(&RAINBOW), [[0, 0xD2, 0x20, 0x12, 8, 0xFF, 0, 0, 0xFF, 0, 0, 0x64, 0x32]]);
        assert!(dart_packets(&Look::UNTOUCHED).is_empty());
        for effect in [Effect::Solid, Effect::Breathing, Effect::Rainbow, Effect::Device] {
            let off = dart_packets(&Look { effect, ..OFF });
            assert_eq!(off.iter().map(|packet| (packet[2], packet[3], packet[11])).collect::<Vec<_>>(), [(0, 0, 0), (0x10, 0, 0)]);
        }
    }

    #[test]
    fn dart_gate() {
        for look in looks() {
            assert!(dart_packets(&look).iter().all(|packet| dart_allowed(packet)));
        }
        let good = [0, 0xD2, 0, 0, 8, 0xFF, 0, 0, 0xFF, 0, 0, 0x64, 0];
        assert!(dart_allowed(&good));
        // Save, DPI, the reactive mode, too bright, an unknown LED, cut short.
        for (at, value) in [(1, 0xDE), (1, 0xD3), (3, 0x30), (11, 0x65), (2, 0x30)] {
            let mut bad = good;
            bad[at] = value;
            assert!(!dart_allowed(&bad), "{bad:02X?}");
        }
        assert!(!dart_allowed(&[0, 0xDE, 0xFF]));
        assert!(!dart_allowed(&good[..12]));
        assert!(!dart_allowed(&[]));
    }

    #[test]
    fn products_are_listed_once() {
        let mut all: Vec<(u16, u16)> = MATRIX_MODELS.iter().map(|(pid, ..)| (RAZER, *pid)).collect();
        all.extend(KRAKENS.iter().map(|(pid, ..)| (RAZER, *pid)));
        all.extend(DARTS.iter().map(|&(vid, pid, ..)| (vid, pid)));
        let count = all.len();
        all.sort_unstable();
        all.dedup();
        assert_eq!((count, all.len()), (23, 23));
        // Laptops, the Core, the mug, mice with single LEDs, Krakens written by memory address.
        for pid in [0x020F, 0x0205, 0x0215, 0x0F07, 0x0043, 0x0208, 0x0560, 0x0504, 0x0510, 0x0527] {
            assert!(!all.contains(&(RAZER, pid)), "{pid:04X}");
        }
        assert!(BY_REGION.iter().chain(EFFECTS_3F).all(|pid| all.contains(&(RAZER, *pid))));
    }
}
