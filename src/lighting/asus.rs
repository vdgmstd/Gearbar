//! ASUS ROG / TUF lights: mice, keyboards, the Balteus mouse mats and the Throne headset stands.
//! 65-byte reports both ways, report 00 (the Balteus: EE), which is byte [0] and left out here:
//!
//!   12 00                                                    firmware version; answered with its echo
//!   12 07                                                    battery of a mouse: [5] level, [10] charging
//!   51 28 ZONE 00 MODE LEVEL R G B 00 00 00                  mouse
//!   51 2C MODE 00 SPEED LEVEL COLOURS 00 02 R G B            keyboard (the zoned TUF K1 and K5: without 02)
//!   51 28 00 00 MODE SPEED LEVEL PATTERN 00 R G B            mat and stand
//!
//! MODE 0 is one colour, 1 breathing, 2 a cycle through the colours; on a stand 1, 2 and 4. Higher
//! modes mean different effects on different models and are never sent. COLOURS is 00, but 10 for the
//! breathing of a zoned keyboard. Off is LEVEL 0. A device that sleeps or does not know a command
//! answers FF AA or zeros.
//!
//! These commands change the running look only. 50 xx saves it to the device's flash and is never
//! sent, and neither are the other 51 xx: DPI, polling rate, sleep timer, key assignments.
//!
//! Facts from OpenRGB (GPL-2.0+, AsusAuraMouse-, Keyboard-, Mousemat- and HeadsetStandController)
//! and G-Helper (GPL-3.0, app/Peripherals); implemented here from those facts. Not tested on
//! hardware.
//!
//! Left out: the Claymore (its source saves on every change), 189E (one id for two mice), 18CD
//! (another layout), the Omni receiver, and the Aura controllers of motherboards: OpenRGB issue 2461
//! reports LEDs of a Prime Z370-A that died after quick changes of the look, cause not known.
use super::{Driver, Effect, Kind, Look, Shown, Target, key_of};
use crate::device::DeviceKind;
use crate::hid::{self, HidColl, HidDev};
use crate::util::Deadline;

pub(super) const DRIVER: Driver = Driver {
    find,
    show,
    holds: |_| true,
    again: Some(|target, look| show(target, look, true)),
    blind: |_| false,
    dims: |_| false,
    open: None,
};

const VID: u16 = 0x0B05;
const REPORT_LEN: u16 = 65;
/// For a look and all that is asked before it.
const REPLY_MS: u64 = 300;
/// While a slider is dragged: the next step matters more than the answer to this one.
const DRAG_MS: u64 = 20;

const VERSION: [u8; 2] = [0x12, 0x00];
const BATTERY: [u8; 2] = [0x12, 0x07];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Layout {
    /// `zone`: the one that stands for the whole mouse. `max`: its brightest level.
    Mouse {
        zone: u8,
        max: u8,
    },
    /// `speed`: the middle one of the model's scale.
    Keyboard {
        speed: u8,
        zoned: bool,
    },
    Mat,
    Stand,
}

struct Model {
    pid: u16,
    /// USB interface; None: told by its usage page alone.
    iface: Option<i32>,
    layout: Layout,
    /// The same for a mouse's cable and its receiver, so that both are one light.
    name: &'static str,
}

const fn model(pid: u16, iface: i32, layout: Layout, name: &'static str) -> Model {
    Model { pid, iface: Some(iface), layout, name }
}

const STEPS: Layout = Layout::Mouse { zone: 3, max: 4 };
const PERCENT: Layout = Layout::Mouse { zone: 3, max: 100 };
/// Lit at the wheel only.
const WHEEL: Layout = Layout::Mouse { zone: 1, max: 100 };
const KEYS: Layout = Layout::Keyboard { speed: 30, zoned: false };
/// Speeds 0-15 instead of 0-255.
const KEYS_15: Layout = Layout::Keyboard { speed: 8, zoned: false };

const MODELS: &[Model] = &[
    model(0x1845, 2, STEPS, "ROG Gladius II"),
    model(0x1877, 2, STEPS, "ROG Gladius II Origin"),
    model(0x18B1, 2, STEPS, "ROG Gladius II Origin COD"),
    model(0x18DD, 0, STEPS, "ROG Gladius II Core"),
    model(0x18A0, 2, STEPS, "ROG Gladius II Wireless"),
    model(0x18E3, 0, STEPS, "ROG Chakram"),
    model(0x18E5, 0, STEPS, "ROG Chakram"),
    model(0x1958, 0, STEPS, "ROG Chakram Core"),
    model(0x1846, 2, STEPS, "ROG Pugio"),
    model(0x1906, 0, STEPS, "ROG Pugio II"),
    model(0x1908, 0, STEPS, "ROG Pugio II"),
    // Does not know the zone for the whole mouse.
    model(0x1847, 2, Layout::Mouse { zone: 0, max: 4 }, "ROG Strix Impact"),
    model(0x18E1, 0, STEPS, "ROG Strix Impact II"),
    model(0x1956, 0, STEPS, "ROG Strix Impact II Electro Punk"),
    model(0x19D2, 0, STEPS, "ROG Strix Impact II Moonlight White"),
    model(0x1947, 0, STEPS, "ROG Strix Impact II Wireless"),
    model(0x1949, 0, STEPS, "ROG Strix Impact II Wireless"),
    model(0x195C, 0, STEPS, "ROG Keris"),
    model(0x195E, 0, STEPS, "ROG Keris Wireless"),
    model(0x1960, 0, STEPS, "ROG Keris Wireless"),
    model(0x1910, 1, STEPS, "TUF Gaming M3"),
    model(0x1898, 2, STEPS, "TUF Gaming M5"),
    model(0x197B, 0, PERCENT, "ROG Gladius III"),
    model(0x1C8D, 0, PERCENT, "ROG Gladius III Core"),
    model(0x197D, 0, PERCENT, "ROG Gladius III Wireless"),
    model(0x197F, 0, PERCENT, "ROG Gladius III Wireless"),
    model(0x1A70, 0, PERCENT, "ROG Gladius III Wireless AimPoint"),
    model(0x1A72, 0, PERCENT, "ROG Gladius III Wireless AimPoint"),
    model(0x1B0A, 0, PERCENT, "ROG Gladius III Wireless AimPoint EVA-02"),
    model(0x1B0C, 0, PERCENT, "ROG Gladius III Wireless AimPoint EVA-02"),
    model(0x1A18, 0, PERCENT, "ROG Chakram X"),
    model(0x1A1A, 0, PERCENT, "ROG Chakram X"),
    model(0x1977, 0, PERCENT, "ROG Spatha X"),
    model(0x1979, 0, PERCENT, "ROG Spatha X"),
    model(0x1A88, 0, PERCENT, "ROG Strix Impact III"),
    model(0x1A66, 0, PERCENT, "ROG Keris Wireless AimPoint"),
    model(0x1A68, 0, PERCENT, "ROG Keris Wireless AimPoint"),
    model(0x1B16, 0, PERCENT, "ROG Keris II Ace"),
    model(0x1C0C, 0, PERCENT, "ROG Keris II Origin"),
    model(0x1D4C, 0, PERCENT, "ROG Keris II Origin KJP"),
    model(0x1A9B, 2, PERCENT, "TUF Gaming M3 Gen II"),
    model(0x1A92, 0, WHEEL, "ROG Harpe Ace Aim Lab Edition"),
    model(0x1A94, 0, WHEEL, "ROG Harpe Ace Aim Lab Edition"),
    model(0x1B63, 0, WHEEL, "ROG Harpe Ace Mini"),
    model(0x1C69, 0, WHEEL, "ROG Harpe II Ace"),
    model(0x1A83, 1, KEYS, "ROG Azoth"),
    model(0x1A85, 1, KEYS, "ROG Azoth"),
    model(0x1B3F, 1, KEYS, "ROG Azoth Extreme"),
    model(0x1CEF, 1, KEYS, "ROG Azoth Extreme SE"),
    model(0x1C24, 1, KEYS, "ROG Azoth X"),
    model(0x1C25, 1, KEYS, "ROG Azoth X"),
    model(0x193C, 1, KEYS, "ROG Falchion"),
    model(0x193E, 1, KEYS, "ROG Falchion"),
    model(0x1B04, 1, KEYS, "ROG Falchion RX"),
    model(0x1A64, 1, KEYS, "ROG Falchion Ace"),
    model(0x1B7E, 1, KEYS, "ROG Falchion Ace HFX"),
    model(0x1C7D, 1, KEYS, "ROG Falchion Ace 75 HE"),
    model(0x1875, 1, KEYS_15, "ROG Strix Flare"),
    model(0x18CF, 1, KEYS_15, "ROG Strix Flare PNK LTD"),
    model(0x18AF, 1, KEYS_15, "ROG Strix Flare COD"),
    model(0x19FE, 1, KEYS, "ROG Strix Flare II"),
    model(0x19FC, 1, KEYS, "ROG Strix Flare II Animate"),
    model(0x18F8, 1, KEYS, "ROG Strix Scope"),
    model(0x190C, 1, KEYS, "ROG Strix Scope TKL"),
    model(0x1954, 1, KEYS, "ROG Strix Scope TKL PNK LTD"),
    model(0x1951, 1, KEYS, "ROG Strix Scope RX"),
    model(0x1A55, 1, KEYS, "ROG Strix Scope RX EVA"),
    model(0x1B12, 1, KEYS, "ROG Strix Scope RX EVA-02"),
    model(0x1A05, 1, KEYS, "ROG Strix Scope RX TKL Wireless Deluxe"),
    model(0x1A07, 1, KEYS, "ROG Strix Scope RX TKL Wireless Deluxe"),
    model(0x19D0, 1, KEYS_15, "ROG Strix Scope NX TKL Moonlight White"),
    model(0x19F6, 1, KEYS, "ROG Strix Scope NX Wireless Deluxe"),
    model(0x19F8, 1, KEYS, "ROG Strix Scope NX Wireless Deluxe"),
    model(0x1AB3, 1, KEYS, "ROG Strix Scope II"),
    model(0x1AB5, 1, KEYS, "ROG Strix Scope II RX"),
    model(0x1AAE, 1, KEYS, "ROG Strix Scope II 96 Wireless"),
    model(0x1B78, 1, KEYS, "ROG Strix Scope II 96 RX Wireless"),
    model(0x1945, 2, Layout::Keyboard { speed: 1, zoned: true }, "TUF Gaming K1"),
    model(0x194B, 1, KEYS_15, "TUF Gaming K3"),
    model(0x1B30, 1, KEYS_15, "TUF Gaming K3 Gen II"),
    model(0x1C5E, 1, KEYS_15, "TUF Gaming K3 Gen II Miku Edition"),
    model(0x1899, 2, Layout::Keyboard { speed: 30, zoned: true }, "TUF Gaming K5"),
    model(0x18AA, 1, KEYS_15, "TUF Gaming K7"),
    Model { pid: 0x1891, iface: None, layout: Layout::Mat, name: "ROG Balteus" },
    Model { pid: 0x1890, iface: None, layout: Layout::Mat, name: "ROG Balteus Qi" },
    model(0x18D9, 0, Layout::Stand, "ROG Throne"),
    model(0x18C5, 0, Layout::Stand, "ROG Throne Qi"),
    model(0x1994, 0, Layout::Stand, "ROG Throne Qi Gundam"),
];

/// Receivers: they answer also while their device sleeps.
const RECEIVERS: &[u16] = &[
    0x18A0, 0x18E5, 0x1908, 0x1949, 0x1960, 0x197F, 0x1A72, 0x1B0C, 0x1A1A, 0x1979, 0x1A68, 0x1A94, 0x1A85, 0x1C25, 0x193E, 0x1A07, 0x19F8,
];

impl Layout {
    fn report(self) -> u8 {
        if self == Layout::Mat { 0xEE } else { 0x00 }
    }

    fn kind(self) -> DeviceKind {
        match self {
            Layout::Mouse { .. } => DeviceKind::Mouse,
            Layout::Keyboard { .. } => DeviceKind::Keyboard,
            Layout::Mat | Layout::Stand => DeviceKind::Other,
        }
    }
}

/// The model of a collection, if it is the one that takes the commands.
fn model_of(c: &HidColl) -> Option<&'static Model> {
    let model = MODELS.iter().find(|m| c.vid == VID && m.pid == c.pid)?;
    let usage = match model.layout {
        Layout::Mouse { .. } => c.page() == 0xFF01,
        Layout::Keyboard { .. } => c.page() == 0xFF00,
        Layout::Mat => (c.page(), c.usage()) == (0xFF06, 0x01),
        // The source names the interface only.
        Layout::Stand => true,
    };
    let fits = usage && model.iface.is_none_or(|iface| iface == c.iface) && (c.in_len(), c.out_len()) == (REPORT_LEN, REPORT_LEN);
    fits.then_some(model)
}

/// The last gate before the device: only the packets described above, field by field.
fn allowed(layout: Layout, packet: &[u8]) -> bool {
    let Some((&report, body)) = packet.split_first() else { return false };
    report == layout.report()
        && match (layout, body) {
            (_, [0x12, 0x00]) => true,
            (Layout::Mouse { .. }, [0x12, 0x07]) => true,
            (Layout::Mouse { zone, max }, [0x51, 0x28, z, 0, mode, level, _, _, _, 0, 0, 0]) => *z == zone && *mode <= 2 && *level <= max,
            (Layout::Keyboard { zoned: false, .. }, [0x51, 0x2C, 0..=2, 0, _, 0..=100, 0, 0, 2, _, _, _]) => true,
            (Layout::Keyboard { zoned: true, .. }, [0x51, 0x2C, 0 | 2, 0, _, 0..=100, 0, 0, _, _, _]) => true,
            (Layout::Keyboard { zoned: true, .. }, [0x51, 0x2C, 1, 0, _, 0..=100, 0x10, 0, _, _, _]) => true,
            (Layout::Mat, [0x51, 0x28, 0, 0, 0..=2, _, 0..=4, 0x00 | 0xFF, 0, _, _, _]) => true,
            (Layout::Stand, [0x51, 0x28, 0, 0, 1 | 2 | 4, _, 0..=4, 0, 0, _, _, _]) => true,
            _ => false,
        }
}

/// None: the device's own lighting, nothing to send.
fn look_packet(layout: Layout, look: &Look) -> Option<Vec<u8>> {
    // Off is one colour, black at level 0: the same whatever was shown before.
    let effect = if look.on { look.effect } else { Effect::Solid };
    let mode = match effect {
        Effect::Solid => 0,
        Effect::Breathing => 1,
        Effect::Rainbow => 2,
        _ => return None,
    };
    let [r, g, b] = if look.on && effect.has_color() { look.rgb() } else { [0; 3] };
    let speed = |moving: u8| if mode == 0 { 0 } else { moving };
    let mut packet = vec![layout.report()];
    match layout {
        Layout::Mouse { zone, max } => packet.extend([0x51, 0x28, zone, 0, mode, look.level(max), r, g, b, 0, 0, 0]),
        Layout::Keyboard { speed: middle, zoned } => {
            // OpenRGB, the only source for the K5, sends 10 with one breathing colour.
            let colours = if zoned && effect == Effect::Breathing { 0x10 } else { 0 };
            packet.extend([0x51, 0x2C, mode, 0, speed(middle), look.level(100), colours, 0]);
            if !zoned {
                packet.push(2);
            }
            packet.extend([r, g, b]);
        }
        Layout::Mat => {
            let pattern = if effect == Effect::Breathing { 0x00 } else { 0xFF };
            packet.extend([0x51, 0x28, 0, 0, mode, speed(1), look.level(4), pattern, 0, r, g, b]);
        }
        Layout::Stand => {
            let mode = [1, 2, 4][usize::from(mode)];
            packet.extend([0x51, 0x28, 0, 0, mode, speed(127), look.level(4), 0, 0, r, g, b]);
        }
    }
    Some(packet)
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Answer {
    /// The command's echo and what follows, without the report number.
    Echo(Vec<u8>),
    /// FF AA.
    Refused,
    /// Zeros instead of the echo.
    Empty,
    Silent,
}

/// None: a report that belongs to something else. `HidDev::read` cuts a report number of 0.
fn answer(packet: &[u8], frame: &[u8]) -> Option<Answer> {
    let (&report, command) = packet.split_first()?;
    let body = if report == 0 { frame } else { frame.strip_prefix(&[report])? };
    if body.len() < 10 {
        return None;
    }
    if body.starts_with(command.get(..2)?) {
        Some(Answer::Echo(body.to_vec()))
    } else if body.starts_with(&[0xFF, 0xAA]) {
        Some(Answer::Refused)
    } else {
        body.starts_with(&[0; 3]).then_some(Answer::Empty)
    }
}

/// None: refused by the gate or not written.
fn ask(d: &HidDev, layout: Layout, packet: &[u8], end: &Deadline) -> Option<Answer> {
    if !allowed(layout, packet) {
        return None;
    }
    d.flush();
    // A write takes a few milliseconds; it also gets its time when the answers used up theirs.
    if !d.write_strict(packet, end.left_ms().max(100)) {
        return None;
    }
    while !end.passed() {
        let Some(frame) = d.read(end.left_ms()) else { break };
        if let Some(answer) = answer(packet, &frame) {
            return Some(answer);
        }
    }
    Some(Answer::Silent)
}

fn read(d: &HidDev, layout: Layout, command: [u8; 2], end: &Deadline) -> Option<Answer> {
    ask(d, layout, &[layout.report(), command[0], command[1]], end)
}

fn identified(layout: Layout, answer: Option<Answer>) -> bool {
    match answer {
        // FA there: a keyboard's collection that is not the one for commands.
        Some(Answer::Echo(body)) => !matches!(layout, Layout::Keyboard { .. }) || body[4] != 0xFA,
        _ => false,
    }
}

/// Whether a receiver's battery answer means that its mouse is off or asleep.
fn mouse_asleep(answer: &Answer) -> bool {
    match answer {
        Answer::Echo(body) => body[4] == 0 && body[9] == 0,
        Answer::Refused | Answer::Empty => true,
        Answer::Silent => false,
    }
}

/// How a look went. Silence counts as shown: the write went through, and not every model is known
/// to answer.
fn shown(answer: Option<Answer>, receiver: bool) -> Shown {
    match answer {
        Some(Answer::Echo(_) | Answer::Silent) => Shown::Yes,
        Some(Answer::Refused | Answer::Empty) if receiver => Shown::Asleep,
        _ => Shown::Failed,
    }
}

fn find(colls: &[HidColl]) -> Vec<Target> {
    let mut known: Vec<(&HidColl, &Model)> = colls.iter().filter_map(|c| Some((c, model_of(c)?))).collect();
    // A mouse on its cable does not answer through its receiver: the cable first.
    known.sort_by_key(|(c, _)| RECEIVERS.contains(&c.pid));
    let mut found: Vec<Target> = Vec::new();
    for (c, model) in known {
        let key = key_of(VID, model.name);
        if found.iter().any(|target| target.key == key) {
            continue;
        }
        let Some(d) = HidDev::open(c) else { continue };
        if !identified(model.layout, read(&d, model.layout, VERSION, &Deadline::in_ms(REPLY_MS))) {
            continue;
        }
        let name = Some(hid::product_string(c)).filter(|name| !name.is_empty()).unwrap_or_else(|| format!("ASUS {}", model.name));
        found.push(Target {
            key,
            name,
            kind: Kind::Device(model.layout.kind()),
            effects: vec![Effect::Solid, Effect::Breathing, Effect::Rainbow],
            coll: c.clone(),
            data: Vec::new(),
            current: None,
            level: None,
        });
    }
    found
}

fn show(target: &Target, look: &Look, settled: bool) -> Shown {
    let Some(Model { layout, .. }) = model_of(&target.coll) else { return Shown::Failed };
    let Some(packet) = look_packet(*layout, look) else { return Shown::Yes };
    let Some(d) = HidDev::open(&target.coll) else { return Shown::Failed };
    let end = Deadline::in_ms(if settled { REPLY_MS } else { DRAG_MS });
    let receiver = RECEIVERS.contains(&target.coll.pid);
    if settled && receiver && layout.kind() == DeviceKind::Mouse {
        match read(&d, *layout, BATTERY, &end) {
            Some(answer) if mouse_asleep(&answer) => return Shown::Asleep,
            Some(_) => {}
            None => return Shown::Failed,
        }
    }
    shown(ask(&d, *layout, &packet, &end), receiver)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Look = Look { on: true, effect: Effect::Solid, color: 0x0000_00FF, brightness: 100, speed: 100, tinted: false };

    fn by_pid(pid: u16) -> Option<&'static Model> {
        MODELS.iter().find(|m| m.pid == pid)
    }

    /// What goes out for `look`, as the whole report.
    fn sent(pid: u16, look: &Look) -> Vec<u8> {
        let layout = by_pid(pid).unwrap().layout;
        let mut packet = look_packet(layout, look).unwrap();
        assert!(allowed(layout, &packet), "{pid:04X} {packet:02X?}");
        packet.resize(65, 0);
        packet
    }

    fn padded(bytes: &[u8]) -> Vec<u8> {
        let mut packet = bytes.to_vec();
        packet.resize(65, 0);
        packet
    }

    #[test]
    fn one_colour_and_off() {
        assert_eq!(sent(0x197B, &RED), padded(&[0x00, 0x51, 0x28, 3, 0, 0, 0x64, 0xFF]));
        assert_eq!(sent(0x18DD, &RED), padded(&[0x00, 0x51, 0x28, 3, 0, 0, 4, 0xFF]));
        assert_eq!(sent(0x197B, &Look { on: false, ..RED }), padded(&[0x00, 0x51, 0x28, 3]));
        assert_eq!(sent(0x1847, &RED)[3], 0);
        assert_eq!(sent(0x1A94, &RED)[3], 1);
        assert_eq!(sent(0x19FE, &RED), padded(&[0x00, 0x51, 0x2C, 0, 0, 0, 0x64, 0, 0, 2, 0xFF]));
        for zoned in [0x1945, 0x1899] {
            assert_eq!(sent(zoned, &RED), padded(&[0x00, 0x51, 0x2C, 0, 0, 0, 0x64, 0, 0, 0xFF]));
        }
        assert_eq!(sent(0x1891, &RED), padded(&[0xEE, 0x51, 0x28, 0, 0, 0, 0, 4, 0xFF, 0, 0xFF]));
        assert_eq!(sent(0x18D9, &RED), padded(&[0x00, 0x51, 0x28, 0, 0, 1, 0, 4, 0, 0, 0xFF]));
        let off = Look { on: false, effect: Effect::Rainbow, ..RED };
        assert_eq!(sent(0x19FE, &off), padded(&[0x00, 0x51, 0x2C, 0, 0, 0, 0, 0, 0, 2]));
        assert_eq!(sent(0x18D9, &off), padded(&[0x00, 0x51, 0x28, 0, 0, 1]));
    }

    #[test]
    fn effects() {
        let breathing = Look { effect: Effect::Breathing, color: 0x0056_3412, brightness: 50, ..RED };
        let rainbow = Look { effect: Effect::Rainbow, ..RED };
        assert_eq!(sent(0x18DD, &breathing), padded(&[0x00, 0x51, 0x28, 3, 0, 1, 2, 0x12, 0x34, 0x56]));
        assert_eq!(sent(0x197B, &rainbow), padded(&[0x00, 0x51, 0x28, 3, 0, 2, 0x64]));
        assert_eq!(sent(0x19FE, &breathing), padded(&[0x00, 0x51, 0x2C, 1, 0, 30, 50, 0, 0, 2, 0x12, 0x34, 0x56]));
        assert_eq!(sent(0x1945, &breathing), padded(&[0x00, 0x51, 0x2C, 1, 0, 1, 50, 0x10, 0, 0x12, 0x34, 0x56]));
        assert_eq!(sent(0x1899, &breathing), padded(&[0x00, 0x51, 0x2C, 1, 0, 30, 50, 0x10, 0, 0x12, 0x34, 0x56]));
        assert_eq!(sent(0x1899, &rainbow), padded(&[0x00, 0x51, 0x2C, 2, 0, 30, 0x64]));
        assert_eq!(sent(0x194B, &rainbow), padded(&[0x00, 0x51, 0x2C, 2, 0, 8, 0x64, 0, 0, 2]));
        assert_eq!(sent(0x1890, &breathing), padded(&[0xEE, 0x51, 0x28, 0, 0, 1, 1, 2, 0, 0, 0x12, 0x34, 0x56]));
        assert_eq!(sent(0x1890, &rainbow), padded(&[0xEE, 0x51, 0x28, 0, 0, 2, 1, 4, 0xFF]));
        assert_eq!(sent(0x18C5, &breathing), padded(&[0x00, 0x51, 0x28, 0, 0, 2, 127, 2, 0, 0, 0x12, 0x34, 0x56]));
        assert_eq!(sent(0x18C5, &rainbow), padded(&[0x00, 0x51, 0x28, 0, 0, 4, 127, 4]));
    }

    #[test]
    fn only_our_packets_pass() {
        for model in MODELS {
            let layout = model.layout;
            for effect in [Effect::Solid, Effect::Breathing, Effect::Rainbow] {
                for (on, color, brightness) in [(true, 0, 1), (true, 0x00FF_FFFF, 100), (false, 0x00FF_FFFF, 100), (true, 0x0050_5050, 55)]
                {
                    sent(model.pid, &Look { on, effect, color, brightness, speed: 100, tinted: false });
                }
            }
            assert_eq!(look_packet(layout, &Look::UNTOUCHED), None);
            let r = layout.report();
            assert!(allowed(layout, &[r, 0x12, 0x00]));
            // Save, DPI and sensor, sleep timer, key assignment, macros, streaming, Omni's switch,
            // the wrong report, nothing at all.
            for denied in [
                &[r, 0x50, 0x03][..],
                &[r, 0x50, 0x55],
                &[r, 0x50, 0x02, 1],
                &[r, 0x51, 0x31, 0, 0, 1],
                &[r, 0x51, 0x35, 0xFF, 0, 0xFF, 1],
                &[r, 0x51, 0x37, 0, 0, 1],
                &[r, 0x51, 0x20, 1, 0, 2],
                &[r, 0x51, 0x29, 1],
                &[r, 0x53, 1, 1, 0],
                &[r, 0xC0, 0x81, 0, 0],
                &[r, 0x73, 0, 0, 0, 1],
                &[r, 0x12, 0x00, 1],
                &[0xEC, 0x3F, 0x55],
                &[0xEC, 0x12, 0x00],
                &[r],
                &[],
            ] {
                assert!(!allowed(layout, denied), "{denied:02X?}");
            }
            let mut look = look_packet(layout, &RED).unwrap();
            look.push(0);
            assert!(!allowed(layout, &look));
        }
    }

    #[test]
    fn values_out_of_range_do_not_pass() {
        // Another zone, a mode of the model's own, too bright.
        for (at, value) in [(3, 1), (4, 1), (5, 3), (6, 5), (10, 1), (12, 1)] {
            let mut packet = look_packet(STEPS, &RED).unwrap();
            packet[at] = value;
            assert!(!allowed(STEPS, &packet), "{at}");
        }
        for (at, value) in [(3, 4), (4, 2), (6, 101), (7, 16), (8, 1), (9, 5)] {
            let mut packet = look_packet(KEYS, &RED).unwrap();
            packet[at] = value;
            assert!(!allowed(KEYS, &packet), "{at}");
        }
        let zoned = Layout::Keyboard { speed: 1, zoned: true };
        for (at, value) in [(3, 1), (3, 3), (4, 1), (6, 101), (7, 1), (7, 16), (8, 1)] {
            let mut packet = look_packet(zoned, &RED).unwrap();
            packet[at] = value;
            assert!(!allowed(zoned, &packet), "{at}");
        }
        for (layout, at, value) in [(Layout::Mat, 5, 3), (Layout::Mat, 7, 5), (Layout::Stand, 5, 0), (Layout::Stand, 5, 5)] {
            let mut packet = look_packet(layout, &RED).unwrap();
            packet[at] = value;
            assert!(!allowed(layout, &packet), "{layout:?} {at}");
        }
        // One device's packet on another.
        assert!(!allowed(KEYS, &look_packet(STEPS, &RED).unwrap()));
        assert!(!allowed(Layout::Stand, &look_packet(PERCENT, &RED).unwrap()));
        assert!(!allowed(KEYS, &[0x00, 0x12, 0x07]));
    }

    /// A report as `HidDev::read` gives it: 64 bytes for report 00.
    fn frame(start: &[u8]) -> Vec<u8> {
        let mut frame = start.to_vec();
        frame.resize(64, 0);
        frame
    }

    #[test]
    fn answers() {
        let version = [0x00, 0x12, 0x00];
        let good = frame(&[0x12, 0x00, 0, 0, 1, 2, 3]);
        assert_eq!(answer(&version, &good), Some(Answer::Echo(good.clone())));
        assert_eq!(answer(&version, &frame(&[0xFF, 0xAA])), Some(Answer::Refused));
        assert_eq!(answer(&version, &frame(&[])), Some(Answer::Empty));
        assert_eq!(answer(&version, &frame(&[0, 0, 0, 0, 7])), Some(Answer::Empty));
        // Another command's answer, an event, cut ones.
        assert_eq!(answer(&version, &frame(&[0x12, 0x07, 0, 0, 50])), None);
        assert_eq!(answer(&version, &frame(&[0x70, 0, 0, 2])), None);
        assert_eq!(answer(&version, &[]), None);
        assert_eq!(answer(&version, &[0x12, 0x00, 0, 0]), None);
        assert_eq!(answer(&[], &good), None);
        assert_eq!(answer(&[0x00], &good), None);
        // The mat numbers its reports.
        let mat = [0xEE, 0x12, 0x00];
        assert_eq!(answer(&mat, &good), None);
        assert_eq!(answer(&mat, &[&[0xEE][..], &good].concat()), Some(Answer::Echo(good.clone())));

        assert!(identified(STEPS, Some(Answer::Echo(good.clone()))));
        assert!(identified(KEYS, Some(Answer::Echo(good))));
        assert!(!identified(KEYS, Some(Answer::Echo(frame(&[0x12, 0x00, 0, 0, 0xFA])))));
        for bad in [None, Some(Answer::Refused), Some(Answer::Empty), Some(Answer::Silent)] {
            assert!(!identified(STEPS, bad));
        }
    }

    #[test]
    fn sleeping_devices() {
        let battery = |level, charging| Answer::Echo(frame(&[0x12, 0x07, 0, 0, level, 0, 0, 0, 0, charging]));
        assert_eq!([battery(3, 0), battery(0, 1), battery(0, 0)].map(|a| mouse_asleep(&a)), [false, false, true]);
        assert_eq!([Answer::Refused, Answer::Empty, Answer::Silent].map(|a| mouse_asleep(&a)), [true, true, false]);
        assert_eq!(shown(Some(Answer::Echo(frame(&[0x51, 0x28]))), true), Shown::Yes);
        assert_eq!(shown(Some(Answer::Silent), true), Shown::Yes);
        assert_eq!((shown(Some(Answer::Refused), true), shown(Some(Answer::Refused), false)), (Shown::Asleep, Shown::Failed));
        assert_eq!(shown(None, true), Shown::Failed);
    }

    #[test]
    fn collections() {
        let coll = |pid, iface, usage_page| HidColl {
            vid: VID,
            pid,
            iface,
            usage_page,
            usage_id: 1,
            input_len: 65,
            output_len: 65,
            ..Default::default()
        };
        let name = |c: &HidColl| model_of(c).map(|m| m.name);
        assert_eq!(name(&coll(0x197B, 0, 0xFF01)), Some("ROG Gladius III"));
        assert_eq!(name(&coll(0x1945, 2, 0xFF00)), Some("TUF Gaming K1"));
        assert_eq!(name(&coll(0x1891, 3, 0xFF06)), Some("ROG Balteus"));
        assert_eq!(name(&coll(0x18D9, 0, 0xFF00)), Some("ROG Throne"));
        // The wrong interface, usage page, maker or length.
        assert_eq!(name(&coll(0x197B, 1, 0xFF01)), None);
        assert_eq!(name(&coll(0x197B, 0, 0xFF00)), None);
        assert_eq!(name(&coll(0x1945, 1, 0xFF00)), None);
        assert_eq!(name(&coll(0x1891, 0, 0xFF07)), None);
        assert_eq!(name(&HidColl { vid: 0x1532, ..coll(0x197B, 0, 0xFF01) }), None);
        assert_eq!(name(&HidColl { output_len: 64, ..coll(0x197B, 0, 0xFF01) }), None);
        assert_eq!(name(&HidColl { input_len: 9, ..coll(0x197B, 0, 0xFF01) }), None);
    }

    #[test]
    fn products_are_listed_once() {
        let mut pids: Vec<u16> = MODELS.iter().map(|m| m.pid).collect();
        pids.sort_unstable();
        pids.dedup();
        assert_eq!((MODELS.len(), pids.len()), (88, 88));
        assert!(RECEIVERS.iter().all(|&pid| by_pid(pid).is_some()));
        // The Claymores, unclear mice, the Omni receiver, motherboards, an ITE lamp array.
        for pid in
            [0x184D, 0x196B, 0x189E, 0x18CD, 0x1ACE, 0x18F3, 0x1939, 0x19AF, 0x1AA6, 0x1BED, 0x1B29, 0x1867, 0x1872, 0x18A3, 0x18A5, 0x19B6]
        {
            assert!(by_pid(pid).is_none(), "{pid:04X}");
        }
    }
}
