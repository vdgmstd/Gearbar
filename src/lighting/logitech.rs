//! Logitech lights: HID++ 2.0 feature 0x8070 ("colour LED effects") of older G mice, headsets and
//! keyboards, over the transport in `crate::drivers::logitech`.
//!
//! Long message, 20 bytes: [11][device][feature index][function << 4 | software id][params...]
//!
//!   root fn0  [80 70]                       the index of the feature, [1] = its flags
//!   fn0       []                            [0] = zones, [3..4] = capabilities
//!   fn1       [zone]                        [0] = zone, [3] = number of effects
//!   fn2       [zone effect]                 [0..1] = the same, [2..3] = effect id
//!   fn3       [zone effect params(10) 00]   shows an effect:
//!                 id 0001  [R G B 02]                       one colour (black: 00 instead of 02)
//!                 id 000A  [R G B period(2) 00 level]       breathing
//!                 id 0003  [00 x5 period(2) level]          colour cycle
//!   fn7       []                            [0] = who has the lights, as in fn8
//!   fn8       [01 00] / [00 00]             the program / the device has the lights
//!
//! The last byte of fn3 is the saving one and always 00. The second byte of fn8 is a saving flag
//! too in one place of OpenRGB; Solaar leaves it 00, and so does this file. An effect has a
//! different index on every model, so indices are looked up by id. Keyboards with single key lights
//! (feature 0x8080) are not claimed with fn8: that breaks their key lights. Neither is a device
//! that refuses fn7, such as the G933: it shows effects without a claim.
//!
//! Only listed models are used, by USB product or, behind a receiver, by the wireless product id
//! in its pairing register: G304/G305, G604 and PRO X Wireless have the feature but no such lights.
//!
//! Facts from OpenRGB (GPL-2.0+, LogitechHIDPP20Controller.cpp, LogitechControllerDetect.cpp),
//! Solaar (GPL-2.0+, settings_templates.py, hidpp20.py, docs/devices), libratbag (MIT, hidpp20.c)
//! and g810-led (GPL-3.0, Keyboard.cpp); implemented here from those facts. Not tested on hardware.
use super::{Driver, Effect, Kind, Look, Shown, Target, key_of};
use crate::device::{self, DeviceKind};
use crate::drivers::logitech::{Hidpp, Reply, parse_pairing, physical_key};
use crate::hid::{self, HidColl};

pub(super) const DRIVER: Driver = Driver {
    find,
    show,
    holds: |_| true,
    again: Some(|target, look| show(target, look, true)),
    blind: |_| false,
    dims: |_| false,
    open: None,
};

const VID: u16 = 0x046D;
/// Not the one of the battery reads, so that neither takes a reply meant for the other: a reply of
/// the root feature does not say which feature was asked for.
const SW_ID: u8 = 0x0C;

const LIGHTS: u16 = 0x8070;
const KEY_LIGHTS: u16 = 0x8080;
/// Feature flag: not for other programs.
const HIDDEN: u8 = 0x40;
/// Capability of fn0: the lights have no colours.
const MONOCHROME: u16 = 0x08;

/// The device index on a cable (and of a headset behind its own dongle).
const DIRECT: u8 = 0xFF;
/// An effect a zone does not have.
const MISSING: u8 = 0xFF;

/// How long to wait for a reply. While showing a look the first silence ends it, so a sleeping
/// device costs one `SHOW_MS`, not one per zone.
const FIND_MS: u64 = 500;
const SHOW_MS: u64 = 250;

const BREATH_MS: u16 = 3000;
const CYCLE_MS: u16 = 5000;

struct Model {
    /// USB product id, 0 without a cable of its own.
    pid: u16,
    /// Wireless product id, 0 for devices without a LIGHTSPEED receiver.
    wpid: u16,
    name: &'static str,
    kind: DeviceKind,
}

const fn model(pid: u16, wpid: u16, name: &'static str, kind: DeviceKind) -> Model {
    Model { pid, wpid, name, kind }
}

const MODELS: &[Model] = &[
    model(0xC332, 0, "G502 Proteus Spectrum", DeviceKind::Mouse),
    model(0xC08B, 0, "G502 HERO", DeviceKind::Mouse),
    model(0xC08D, 0x407F, "G502 LIGHTSPEED", DeviceKind::Mouse),
    model(0xC083, 0, "G403 Prodigy", DeviceKind::Mouse),
    model(0xC08F, 0, "G403 HERO", DeviceKind::Mouse),
    model(0xC082, 0x405D, "G403 Wireless", DeviceKind::Mouse),
    model(0xC087, 0x4070, "G703 LIGHTSPEED", DeviceKind::Mouse),
    model(0xC090, 0x4086, "G703 HERO", DeviceKind::Mouse),
    model(0xC081, 0x4053, "G900", DeviceKind::Mouse),
    model(0xC086, 0x4067, "G903 LIGHTSPEED", DeviceKind::Mouse),
    model(0xC088, 0x4079, "G PRO Wireless", DeviceKind::Mouse),
    model(0, 0x405F, "POWERPLAY", DeviceKind::Other),
    model(0x0A5B, 0, "G933", DeviceKind::Headset),
    model(0x0A5C, 0, "G633", DeviceKind::Headset),
    model(0x0A87, 0, "G935", DeviceKind::Headset),
    model(0x0A89, 0, "G635", DeviceKind::Headset),
    model(0x0AB5, 0, "G733", DeviceKind::Headset),
    model(G733_NO_INFO, 0, "G733", DeviceKind::Headset),
    model(0x0B1F, 0, "G733", DeviceKind::Headset),
    model(0x0A78, 0, "G560", DeviceKind::Speaker),
    model(0xC336, 0, "G213", DeviceKind::Keyboard),
    model(0xC330, 0, "G410", DeviceKind::Keyboard),
    model(0xC342, 0, "G512", DeviceKind::Keyboard),
    model(0xC33C, 0, "G513", DeviceKind::Keyboard),
    model(0xC331, 0, "G810", DeviceKind::Keyboard),
    model(0xC337, 0, "G810", DeviceKind::Keyboard),
    model(0xC32B, 0, "G910", DeviceKind::Keyboard),
    model(0xC335, 0, "G910", DeviceKind::Keyboard),
    model(0xC339, 0, "G PRO Keyboard", DeviceKind::Keyboard),
];

/// Some G733 answer fn0 with an error; they have two zones.
const G733_NO_INFO: u16 = 0x0AFE;

/// LIGHTSPEED receivers the wireless models can be paired to; C53A is the Powerplay mat.
const RECEIVERS: &[u16] = &[0xC539, 0xC53A, 0xC541, 0xC545, 0xC547];

fn wired_model(c: &HidColl) -> Option<&'static Model> {
    let model = MODELS.iter().find(|m| m.pid != 0 && (VID, m.pid) == (c.vid, c.pid))?;
    let usage = match model.kind {
        DeviceKind::Keyboard => (0xFF43, 0x0602),
        DeviceKind::Headset | DeviceKind::Speaker => (0xFF43, 0x0202),
        _ => (0xFF00, 0x0002),
    };
    ((c.page(), c.usage()) == usage && c.out_len() == 20).then_some(model)
}

fn wireless_model(wpid: u16) -> Option<&'static Model> {
    MODELS.iter().find(|m| m.wpid != 0 && m.wpid == wpid)
}

fn is_receiver(c: &HidColl) -> bool {
    c.vid == VID && RECEIVERS.contains(&c.pid) && (c.page(), c.usage(), c.out_len()) == (0xFF00, 0x0002, 20)
}

/// The light's name. A device with a cable and a receiver has the listed one on both, because its
/// key is made of it and a receiver only knows its own product string.
fn name_of(model: &Model, product: &str) -> String {
    let name = if model.wpid != 0 || product.is_empty() { model.name } else { product };
    if name.to_lowercase().starts_with("logitech") { name.to_string() } else { format!("Logitech {name}") }
}

// ---- messages ----------------------------------------------------------------------------------

/// The last gate before the device. A feature index can only be the one of 0x8070: no other
/// feature is looked up except 0x8080, whose index is not used.
fn allowed(idx: u8, b2: u8, b3: u8, params: &[u8]) -> bool {
    match (b2, b3 >> 4) {
        (0x00, 0) => [LIGHTS, KEY_LIGHTS].iter().any(|id| id.to_be_bytes() == params),
        // The pairing registers of a receiver, read only.
        (0x83, _) => (idx, b3) == (DIRECT, 0xB5) && matches!(params, [0x20..=0x26]),
        (0x01..=0x7F, 0 | 7) => params.is_empty(),
        (0x01..=0x7F, 1) => params.len() == 1,
        (0x01..=0x7F, 2) => params.len() == 2,
        (0x01..=0x7F, 3) => params.len() == 13 && params[12] == 0,
        (0x01..=0x7F, 8) => matches!(params, [0 | 1, 0]),
        _ => false,
    }
}

/// Asks a feature of the device `idx`.
fn ask(h: &Hidpp, idx: u8, feature: u8, function: u8, params: &[u8], timeout_ms: u64) -> Reply {
    let b3 = function << 4 | SW_ID;
    if !allowed(idx, feature, b3, params) {
        return Reply::None;
    }
    h.request(idx, feature, b3, params, false, timeout_ms)
}

/// The wireless product id paired on `slot` (1-7), Some(None) for an empty one; None: the receiver
/// does not answer.
fn paired(h: &Hidpp, slot: u8, timeout_ms: u64) -> Option<Option<u16>> {
    let sub = 0x20 + slot - 1;
    if !allowed(DIRECT, 0x83, 0xB5, &[sub]) {
        return None;
    }
    match h.request(DIRECT, 0x83, 0xB5, &[sub], true, timeout_ms) {
        Reply::Ok(p) => Some(parse_pairing(sub, &p).map(|(wpid, _)| wpid)),
        Reply::Err(_) => Some(None),
        Reply::None => None,
    }
}

/// The index of a feature, 0 without it or when it is hidden; None: no usable reply.
fn index_of(send: &mut impl FnMut(u8, u8, &[u8]) -> Reply, feature: u16) -> Option<u8> {
    match send(0x00, 0, &feature.to_be_bytes()) {
        Reply::Ok(p) => match p[..] {
            [_, flags, ..] if flags & HIDDEN != 0 => Some(0),
            [index @ 0..0x80, _, ..] => Some(index),
            _ => None,
        },
        _ => None,
    }
}

fn zone_count(pid: u16, reply: &Reply) -> Option<u8> {
    match reply {
        Reply::Ok(p) => match p[..] {
            [zones @ 1..=8, _, _, hi, lo, ..] if u16::from_be_bytes([hi, lo]) & MONOCHROME == 0 => Some(zones),
            _ => None,
        },
        Reply::Err(_) if pid == G733_NO_INFO => Some(2),
        _ => None,
    }
}

/// A zone with the indices of its effects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Zone {
    zone: u8,
    solid: u8,
    breathing: u8,
    rainbow: u8,
}

/// What identification learnt, kept in `Target::data`.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Lights {
    /// The index of the feature.
    feature: u8,
    /// Whether the lights have to be claimed first, and can be given back.
    claim: bool,
    zones: Vec<Zone>,
}

impl Lights {
    fn to_bytes(&self) -> Vec<u8> {
        let zones = self.zones.iter().flat_map(|z| [z.zone, z.solid, z.breathing, z.rainbow]);
        [self.feature, u8::from(self.claim)].into_iter().chain(zones).collect()
    }

    fn from_bytes(bytes: &[u8]) -> Option<Lights> {
        let [feature, claim, zones @ ..] = bytes else { return None };
        let zones = zones.as_chunks::<4>().0.iter().map(|&[zone, solid, breathing, rainbow]| Zone { zone, solid, breathing, rainbow });
        Some(Lights { feature: *feature, claim: *claim != 0, zones: zones.collect() })
    }

    fn effects(&self) -> Vec<Effect> {
        // Every zone has to know an effect for it to be offered.
        let all = |index: fn(&Zone) -> u8| self.zones.iter().all(|z| index(z) != MISSING);
        let mut effects = vec![Effect::Solid];
        effects.extend(all(|z| z.breathing).then_some(Effect::Breathing));
        effects.extend(all(|z| z.rainbow).then_some(Effect::Rainbow));
        effects.extend(self.claim.then_some(Effect::Device));
        effects
    }
}

/// Reads one zone; Some(None): a zone that cannot show a colour.
fn read_zone(send: &mut impl FnMut(u8, u8, &[u8]) -> Reply, feature: u8, zone: u8) -> Option<Option<Zone>> {
    let Reply::Ok(p) = send(feature, 1, &[zone]) else { return None };
    let [z, _, _, effects, ..] = p[..] else { return None };
    if z != zone {
        return None;
    }
    let mut found = Zone { zone, solid: MISSING, breathing: MISSING, rainbow: MISSING };
    for effect in 0..effects.min(32) {
        let p = match send(feature, 2, &[zone, effect]) {
            Reply::Ok(p) => p,
            Reply::Err(_) => continue,
            Reply::None => return None,
        };
        match p[..] {
            [z, e, hi, lo, ..] if (z, e) == (zone, effect) => match u16::from_be_bytes([hi, lo]) {
                0x0001 => found.solid = effect,
                0x000A => found.breathing = effect,
                0x0003 => found.rainbow = effect,
                _ => {}
            },
            _ => return None,
        }
    }
    Some((found.solid != MISSING).then_some(found))
}

/// Reads what the lights can do. None unless every reply makes sense.
fn identify(pid: u16, mut send: impl FnMut(u8, u8, &[u8]) -> Reply) -> Option<Lights> {
    let feature = index_of(&mut send, LIGHTS).filter(|&index| index != 0)?;
    let claim = index_of(&mut send, KEY_LIGHTS)? == 0
        && match send(feature, 7, &[]) {
            Reply::Ok(p) if matches!(p[..], [0 | 1, ..]) => true,
            Reply::Err(_) => false,
            _ => return None,
        };
    let count = zone_count(pid, &send(feature, 0, &[]))?;
    let mut zones = Vec::new();
    for zone in 0..count {
        zones.extend(read_zone(&mut send, feature, zone)?);
    }
    (!zones.is_empty()).then_some(Lights { feature, claim, zones })
}

/// The parameters of fn3 that show a look on a zone.
fn effect_params(zone: &Zone, look: &Look) -> [u8; 13] {
    let mut p = [0u8; 13];
    p[0] = zone.zone;
    match look.effect {
        Effect::Breathing if look.on && zone.breathing != MISSING => {
            p[1] = zone.breathing;
            p[2..5].copy_from_slice(&look.rgb());
            p[5..7].copy_from_slice(&BREATH_MS.to_be_bytes());
            p[8] = look.level(100);
        }
        Effect::Rainbow if look.on && zone.rainbow != MISSING => {
            p[1] = zone.rainbow;
            p[7..9].copy_from_slice(&CYCLE_MS.to_be_bytes());
            p[9] = look.level(100);
        }
        // One colour has no brightness of its own; off is black.
        _ => {
            let rgb = look.dimmed();
            p[1] = zone.solid;
            p[2..5].copy_from_slice(&rgb);
            p[5] = if rgb == [0; 3] { 0 } else { 2 };
        }
    }
    p
}

/// Shows a look; `silent` is the answer when the device gives none.
fn paint(lights: &Lights, look: &Look, silent: Shown, mut send: impl FnMut(u8, u8, &[u8]) -> Reply) -> Shown {
    // Another device can sit on the slot by now, with another feature on this index.
    match index_of(&mut send, LIGHTS) {
        Some(index) if index == lights.feature => {}
        Some(_) => return Shown::Failed,
        None => return silent,
    }
    let ours = !look.on || look.effect != Effect::Device;
    if lights.claim {
        match send(lights.feature, 8, &[u8::from(ours), 0]) {
            Reply::None => return silent,
            Reply::Err(_) if !ours => return Shown::Failed,
            // Without the claim the zones may still answer; they tell.
            _ => {}
        }
    }
    let mut shown = Shown::Yes;
    for zone in lights.zones.iter().filter(|_| ours) {
        match send(lights.feature, 3, &effect_params(zone, look)) {
            Reply::Ok(_) => {}
            Reply::Err(_) => shown = Shown::Failed,
            Reply::None => return silent,
        }
    }
    shown
}

// ---- driver ------------------------------------------------------------------------------------

/// Opens a collection; for a receiver with the short-message one next to it, which its registers
/// are read through.
fn open(c: &HidColl, colls: &[HidColl]) -> Option<Hidpp> {
    let short = colls.iter().find(|s| {
        is_receiver(c)
            && (s.vid, s.pid, s.page(), s.usage(), s.out_len()) == (c.vid, c.pid, 0xFF00, 0x0001, 7)
            && physical_key(s) == physical_key(c)
    });
    Hidpp::open(short, Some(c))
}

/// `Target::data`: device index, wireless product id (0 on a cable), then the lights.
fn target(c: &HidColl, idx: u8, model: &Model, lights: &Lights) -> Target {
    let product = if idx == DIRECT { hid::product_string(c) } else { String::new() };
    let name = name_of(model, &product);
    let wpid = if idx == DIRECT { 0 } else { model.wpid };
    let mut data = vec![idx];
    data.extend(wpid.to_be_bytes());
    data.extend(lights.to_bytes());
    Target {
        key: key_of(VID, &name),
        name,
        kind: Kind::Device(model.kind),
        effects: lights.effects(),
        coll: c.clone(),
        data,
        current: None,
        level: None,
    }
}

fn find(colls: &[HidColl]) -> Vec<Target> {
    let mut found = Vec::new();
    for c in colls {
        if let Some(model) = wired_model(c) {
            let lights = open(c, colls)
                .and_then(|h| identify(c.pid, |feature, function, params| ask(&h, DIRECT, feature, function, params, FIND_MS)));
            found.extend(lights.map(|lights| target(c, DIRECT, model, &lights)));
        } else if is_receiver(c) {
            let Some(h) = open(c, colls) else { continue };
            // Slot 7 is the Powerplay mat itself.
            for slot in 1..=7 {
                let Some(wpid) = paired(&h, slot, FIND_MS) else { break };
                let Some(model) = wpid.and_then(wireless_model) else { continue };
                let lights = identify(c.pid, |feature, function, params| ask(&h, slot, feature, function, params, FIND_MS));
                found.extend(lights.map(|lights| target(c, slot, model, &lights)));
            }
        }
    }
    found
}

fn show(target: &Target, look: &Look, _settled: bool) -> Shown {
    let [idx, hi, lo, lights @ ..] = &target.data[..] else { return Shown::Failed };
    let (idx, wpid) = (*idx, u16::from_be_bytes([*hi, *lo]));
    let Some(lights) = Lights::from_bytes(lights) else { return Shown::Failed };
    let Some(h) = open(&target.coll, &device::colls_of(target.coll.vid, target.coll.pid)) else { return Shown::Failed };
    // A slot paired anew since the last search can hold a model that is not listed.
    if idx != DIRECT && paired(&h, idx, SHOW_MS) != Some(Some(wpid)) {
        return Shown::Failed;
    }
    // Headsets are switched off behind a dongle that stays.
    let silent = if idx != DIRECT || target.kind == Kind::Device(DeviceKind::Headset) { Shown::Asleep } else { Shown::Failed };
    paint(&lights, look, silent, |feature, function, params| ask(&h, idx, feature, function, params, SHOW_MS))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drivers::logitech::{self, message};

    const RED: Look = Look { on: true, effect: Effect::Solid, color: 0x0000_00FF, brightness: 100, speed: 100, tinted: false };
    const ZONE: Zone = Zone { zone: 0, solid: 1, breathing: 3, rainbow: 2 };

    /// A device with feature 0x8070 on index 7: every zone has off, one colour, cycle and breathing.
    struct Fake {
        zones: u8,
        key_lights: u8,
        flags: u8,
        caps: u8,
        /// Answers this (feature, function) with `answer` instead.
        odd: Option<(u8, u8)>,
        answer: fn() -> Reply,
        sent: Vec<(u8, u8, Vec<u8>)>,
    }

    impl Fake {
        fn new() -> Fake {
            Fake { zones: 2, key_lights: 0, flags: 0, caps: 0, odd: None, answer: || Reply::None, sent: Vec::new() }
        }

        fn send(&mut self, feature: u8, function: u8, params: &[u8]) -> Reply {
            assert!(allowed(1, feature, function << 4 | SW_ID, params), "{feature:02X} {function} {params:02X?}");
            self.sent.push((feature, function, params.to_vec()));
            if self.odd == Some((feature, function)) {
                return (self.answer)();
            }
            let mut reply = match (feature, function, params) {
                (0, 0, [0x80, 0x70]) => vec![7, self.flags, 4],
                (0, 0, [0x80, 0x80]) => vec![self.key_lights, 0, 0],
                (7, 0, _) => vec![self.zones, 0, 0, 0, self.caps],
                (7, 1, [zone]) => vec![*zone, 0, 1, 4, 0],
                (7, 2, [zone, effect]) => vec![*zone, *effect, 0, [0x00, 0x01, 0x03, 0x0A][usize::from(*effect)]],
                (7, 3 | 7 | 8, _) => params.to_vec(),
                _ => return Reply::Err(2),
            };
            reply.resize(16, 0);
            Reply::Ok(reply)
        }

        fn identify(&mut self, pid: u16) -> Option<Lights> {
            identify(pid, |f, n, p| self.send(f, n, p))
        }

        fn paint(&mut self, lights: &Lights, look: &Look) -> Shown {
            self.sent.clear();
            paint(lights, look, Shown::Asleep, |f, n, p| self.send(f, n, p))
        }

        /// The functions of the lights that were called after the feature was looked up.
        fn functions(&self) -> Vec<u8> {
            self.sent.iter().filter(|(feature, ..)| *feature != 0).map(|(_, function, _)| *function).collect()
        }
    }

    /// A golden message with the zeros up to its 20 bytes.
    fn padded(bytes: &[u8]) -> Vec<u8> {
        let mut message = bytes.to_vec();
        message.resize(20, 0);
        message
    }

    #[test]
    fn golden_messages() {
        // Written with the software id of the battery reads.
        let sent =
            |feature: u8, function: u8, params: &[u8]| message(true, DIRECT, feature, function << 4 | logitech::SW_ID, params).unwrap();
        assert_eq!(sent(0, 0, &LIGHTS.to_be_bytes()), padded(&[0x11, 0xFF, 0x00, 0x0D, 0x80, 0x70]));
        assert_eq!(sent(7, 0, &[]), padded(&[0x11, 0xFF, 0x07, 0x0D]));
        assert_eq!(sent(7, 8, &[1, 0]), padded(&[0x11, 0xFF, 0x07, 0x8D, 0x01]));
        let shown = |look: &Look, zone: Zone| sent(7, 3, &effect_params(&zone, look));
        assert_eq!(shown(&RED, ZONE), padded(&[0x11, 0xFF, 0x07, 0x3D, 0x00, 0x01, 0xFF, 0x00, 0x00, 0x02]));
        let breathing = Look { effect: Effect::Breathing, ..RED };
        assert_eq!(
            shown(&breathing, Zone { breathing: 1, ..ZONE }),
            padded(&[0x11, 0xFF, 0x07, 0x3D, 0x00, 0x01, 0xFF, 0x00, 0x00, 0x0B, 0xB8, 0x00, 0x64])
        );
        let black = padded(&[0x11, 0xFF, 0x07, 0x3D, 0x00, 0x01]);
        for effect in [Effect::Solid, Effect::Breathing, Effect::Rainbow, Effect::Device] {
            assert_eq!(shown(&Look { on: false, effect, ..RED }, ZONE), black);
        }
        assert_eq!(shown(&Look { color: 0, ..RED }, ZONE), black);
    }

    #[test]
    fn looks_as_effects() {
        let half = Look { brightness: 50, color: 0x0010_80FF, ..RED };
        assert_eq!(effect_params(&Zone { zone: 1, ..ZONE }, &half), [1, 1, 0x80, 0x40, 0x08, 2, 0, 0, 0, 0, 0, 0, 0]);
        let breathing = Look { effect: Effect::Breathing, ..half };
        assert_eq!(effect_params(&ZONE, &breathing), [0, 3, 0xFF, 0x80, 0x10, 0x0B, 0xB8, 0, 50, 0, 0, 0, 0]);
        let rainbow = Look { effect: Effect::Rainbow, ..half };
        assert_eq!(effect_params(&ZONE, &rainbow), [0, 2, 0, 0, 0, 0, 0, 0x13, 0x88, 50, 0, 0, 0]);
        // An effect the zone does not have becomes one colour.
        assert_eq!(effect_params(&Zone { rainbow: MISSING, ..ZONE }, &rainbow), effect_params(&ZONE, &half));
    }

    #[test]
    fn only_safe_messages_pass() {
        let call = |function: u8, params: &[u8]| allowed(DIRECT, 7, function << 4 | SW_ID, params);
        for zone in [0, 7, 0xFF] {
            for effect in [Effect::Solid, Effect::Breathing, Effect::Rainbow, Effect::Device] {
                for (color, on) in [(0, true), (0x00FF_FFFF, true), (0x00FF_FFFF, false)] {
                    let zone = Zone { zone, solid: 0xFE, breathing: 0xFE, rainbow: 0xFE };
                    assert!(call(3, &effect_params(&zone, &Look { on, effect, color, brightness: 100, speed: 100, tinted: false })));
                }
            }
        }
        // Saving, in RAM and flash or with a power mode, and a length that hides it.
        for last in [1, 2, 4, 0xFF] {
            let mut params = effect_params(&ZONE, &RED);
            params[12] = last;
            assert!(!call(3, &params));
        }
        assert!(!call(3, &[0; 14]) && !call(3, &[0; 12]) && !call(3, &[]));
        assert!(call(8, &[1, 0]) && call(8, &[0, 0]));
        assert!(!call(8, &[1, 1]) && !call(8, &[0, 1]) && !call(8, &[2, 0]) && !call(8, &[1]) && !call(8, &[1, 0, 1]));
        // The stored settings and everything else of the feature.
        for function in [4, 5, 6, 9, 10, 11, 12, 13, 14, 15] {
            assert!(!call(function, &[]) && !call(function, &[0, 0]));
        }
        assert!(call(7, &[]) && !call(7, &[1]));
        // Other features: 0x8071, on-board profiles, host mode, DPI, report rate, firmware update.
        for feature in [0x8071u16, 0x8100, 0x8101, 0x2201, 0x2202, 0x8060, 0x00C2, 0x00D0] {
            assert!(!allowed(DIRECT, 0, SW_ID, &feature.to_be_bytes()));
        }
        assert!(!allowed(DIRECT, 0, 0x10 | SW_ID, &LIGHTS.to_be_bytes()));
        // Receivers: reading the pairing registers, nothing written, no other register.
        assert!(allowed(DIRECT, 0x83, 0xB5, &[0x20]) && allowed(DIRECT, 0x83, 0xB5, &[0x26]));
        assert!(!allowed(1, 0x83, 0xB5, &[0x20]) && !allowed(DIRECT, 0x83, 0xB5, &[0x27]) && !allowed(DIRECT, 0x83, 0xF1, &[0x20]));
        for sub_id in [0x80, 0x81, 0x82, 0x8F, 0xFF] {
            assert!(!allowed(DIRECT, sub_id, 0xB5, &[0x20]) && !allowed(DIRECT, sub_id, 0xB2, &[0x20]));
        }
    }

    #[test]
    fn battery_reads_and_lights_have_their_own_replies() {
        assert_ne!(SW_ID, logitech::SW_ID);
        // 0 is for the device's own messages.
        assert!((1..=0x0F).contains(&SW_ID));
    }

    #[test]
    fn a_mouse_is_identified() {
        let mut fake = Fake::new();
        let lights = fake.identify(0xC08D).unwrap();
        assert_eq!(lights, Lights { feature: 7, claim: true, zones: vec![ZONE, Zone { zone: 1, ..ZONE }] });
        assert_eq!(lights.effects(), [Effect::Solid, Effect::Breathing, Effect::Rainbow, Effect::Device]);
        assert_eq!(Lights::from_bytes(&lights.to_bytes()), Some(lights));
        // Only questions so far.
        assert!(fake.functions().iter().all(|function| [0, 1, 2, 7].contains(function)));
        // One zone without an effect takes it from the whole light.
        let less = Lights { feature: 7, claim: true, zones: vec![ZONE, Zone { breathing: MISSING, ..ZONE }] };
        assert_eq!(less.effects(), [Effect::Solid, Effect::Rainbow, Effect::Device]);
    }

    #[test]
    fn a_keyboard_with_key_lights_is_not_claimed() {
        let mut fake = Fake { key_lights: 12, ..Fake::new() };
        let lights = fake.identify(0xC331).unwrap();
        assert!(!lights.claim && !lights.effects().contains(&Effect::Device));
        assert_eq!(fake.paint(&lights, &RED), Shown::Yes);
        assert_eq!(fake.functions(), [3, 3]);
        assert_eq!(fake.paint(&lights, &Look::UNTOUCHED), Shown::Yes);
        assert!(fake.functions().is_empty());
    }

    #[test]
    fn a_headset_that_cannot_be_claimed_still_shows_looks() {
        let mut fake = Fake { odd: Some((7, 7)), answer: || Reply::Err(7), ..Fake::new() };
        let lights = fake.identify(0x0A5B).unwrap();
        assert!(!lights.claim && !lights.effects().contains(&Effect::Device));
        assert_eq!(fake.paint(&lights, &RED), Shown::Yes);
        assert_eq!(fake.functions(), [3, 3]);
    }

    #[test]
    fn odd_replies_identify_nothing() {
        let short: fn() -> Reply = || Reply::Ok(vec![0, 0]);
        let garbage: fn() -> Reply = || Reply::Ok(vec![0xEE; 16]);
        for answer in [|| Reply::None, || Reply::Ok(vec![]), garbage] {
            assert_eq!(Fake { odd: Some((7, 7)), answer, ..Fake::new() }.identify(0xC08D), None);
        }
        for answer in [|| Reply::None, || Reply::Ok(vec![]), short, garbage] {
            for odd in [(0, 0), (7, 0), (7, 1), (7, 2)] {
                let mut fake = Fake { odd: Some(odd), answer, ..Fake::new() };
                assert_eq!(fake.identify(0xC08D), None, "{odd:?}");
                assert!(fake.functions().iter().all(|function| [0, 1, 2, 7].contains(function)));
            }
        }
        for odd in [(0, 0), (7, 0), (7, 1), (7, 2)] {
            assert_eq!(Fake { odd: Some(odd), answer: || Reply::Err(5), ..Fake::new() }.identify(0xC08D), None, "{odd:?}");
        }
        // No zones or too many, one colour only, and a hidden feature.
        assert_eq!(Fake { zones: 0, ..Fake::new() }.identify(0xC08D), None);
        assert_eq!(Fake { zones: 9, ..Fake::new() }.identify(0xC08D), None);
        assert_eq!(Fake { caps: 0x08, ..Fake::new() }.identify(0xC08D), None);
        assert_eq!(Fake { flags: 0x60, ..Fake::new() }.identify(0xC08D), None);
        // The G733 that does not tell its two zones.
        let mut quiet = Fake { odd: Some((7, 0)), answer: || Reply::Err(5), ..Fake::new() };
        assert_eq!(quiet.identify(G733_NO_INFO).map(|lights| lights.zones.len()), Some(2));
    }

    #[test]
    fn looks_are_shown_on_every_zone() {
        let mut fake = Fake::new();
        let lights = fake.identify(0xC08D).unwrap();
        assert_eq!(fake.paint(&lights, &RED), Shown::Yes);
        assert_eq!(fake.functions(), [8, 3, 3]);
        assert_eq!(fake.sent[1], (7, 8, vec![1, 0]));
        // The device's own lighting: given back, no colour written.
        assert_eq!(fake.paint(&lights, &Look::UNTOUCHED), Shown::Yes);
        assert_eq!(fake.sent[1..], [(7, 8, vec![0, 0])]);
        assert_eq!(fake.paint(&lights, &Look { on: false, ..Look::UNTOUCHED }), Shown::Yes);
        assert_eq!(fake.functions(), [8, 3, 3]);
        // Asleep, refused, and another device on the slot.
        fake.odd = Some((0, 0));
        assert_eq!(fake.paint(&lights, &RED), Shown::Asleep);
        assert!(fake.functions().is_empty());
        fake.odd = Some((7, 3));
        assert_eq!(fake.paint(&lights, &RED), Shown::Asleep);
        fake.answer = || Reply::Err(5);
        assert_eq!(fake.paint(&lights, &RED), Shown::Failed);
        fake.odd = None;
        assert_eq!(fake.paint(&Lights { feature: 6, ..lights }, &RED), Shown::Failed);
        assert!(fake.functions().is_empty());
    }

    #[test]
    fn models_are_listed_once() {
        for id in [|m: &Model| m.pid, |m: &Model| m.wpid] {
            let mut ids: Vec<u16> = MODELS.iter().map(id).filter(|&id| id != 0).collect();
            let count = ids.len();
            ids.sort_unstable();
            ids.dedup();
            assert_eq!(count, ids.len());
        }
        // G305 (and its receiver), G604, PRO X Wireless, G413, G610, G903 HERO.
        for pid in [0xC53F, 0x4074, 0x4085, 0x4093, 0xC33A, 0xC333, 0xC338, 0xC091, 0x4087] {
            assert!(!MODELS.iter().any(|m| m.pid == pid || m.wpid == pid) && !RECEIVERS.contains(&pid), "{pid:04X}");
        }
        assert!(wireless_model(0).is_none());
    }

    #[test]
    fn collections_are_matched_by_usage() {
        let coll =
            |pid, usage_page, usage_id, output_len| HidColl { vid: VID, pid, usage_page, usage_id, output_len, ..Default::default() };
        assert_eq!(wired_model(&coll(0xC08D, 0xFF00, 2, 20)).map(|m| m.name), Some("G502 LIGHTSPEED"));
        assert_eq!(wired_model(&coll(0xC331, 0xFF43, 0x0602, 20)).map(|m| m.name), Some("G810"));
        assert_eq!(wired_model(&coll(0x0AB5, 0xFF43, 0x0202, 20)).map(|m| m.name), Some("G733"));
        assert!(wired_model(&coll(0xC08D, 0xFF00, 1, 7)).is_none());
        assert!(wired_model(&coll(0xC331, 0xFF43, 0x0604, 64)).is_none());
        assert!(wired_model(&coll(0, 0xFF00, 2, 20)).is_none());
        assert!(wired_model(&HidColl { vid: 0x1532, ..coll(0xC08D, 0xFF00, 2, 20) }).is_none());
        assert!(is_receiver(&coll(0xC539, 0xFF00, 2, 20)) && !is_receiver(&coll(0xC539, 0xFF00, 1, 7)));
    }

    #[test]
    fn names_are_the_same_on_cable_and_receiver() {
        let (both, cable) = (wireless_model(0x407F).unwrap(), MODELS.iter().find(|m| m.pid == 0x0A5B).unwrap());
        assert_eq!(name_of(both, "G502 LIGHTSPEED Wireless Gaming Mouse"), name_of(both, ""));
        assert_eq!(name_of(both, ""), "Logitech G502 LIGHTSPEED");
        assert_eq!(name_of(cable, "Logitech G933 Gaming Wireless Headset"), "Logitech G933 Gaming Wireless Headset");
        assert_eq!(name_of(cable, "Gaming Headset"), "Logitech Gaming Headset");
        assert_eq!(name_of(cable, ""), "Logitech G933");
    }
}
