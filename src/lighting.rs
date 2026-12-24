//! The lights of keyboards, mice, motherboards (case fans, strips) and hubs: one simple look per
//! light (on, effect, colour, brightness), whatever its maker.
//!
//! A driver finds the lights it knows without changing them and shows a look on them. Everything
//! runs on one worker thread, and only after the user changed a light: a light never touched in
//! GearBar is left alone. Drivers write to the device's volatile memory only, so the worker shows
//! the chosen look again when GearBar starts, a device comes back or the PC wakes up. Windows
//! keeps the look of its own ("Dynamic Lighting") lights itself.
//!
//! Some effects GearBar draws itself (`scenes`), on lights that take single colours: they are sent
//! picture by picture (`stage`), so they show only while GearBar runs. When it closes, one colour of
//! theirs stays.
use std::collections::{BTreeMap, BTreeSet};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::Duration;

use serde_json::{Value, json};

use crate::device::{self, DeviceKind};
use crate::drivers::logitech::physical_key;
use crate::hid::{self, HidColl};
use stage::Stream;

mod asus;
mod hubs;
pub mod keys;
mod lianli;
mod logitech;
mod razer;
mod scenes;
mod smallones;
mod stage;
mod steelseries;
mod windows;

pub use scenes::{Clocks, Lamp, MIDDLE, place, preview, set_battery};

/// The key of the row that changes every light at once.
pub const ALL: &str = "light:*";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    Solid,
    Breathing,
    Rainbow,
    /// The device's own lighting (or its maker's program): GearBar shows nothing on it.
    Device,
    // Drawn by GearBar (`scenes`):
    Wave,
    Aurora,
    Campfire,
    Ocean,
    Storm,
    Fireflies,
    Comet,
    Heartbeat,
    /// Keys flare up when they are pressed.
    Keys,
    /// The sky at this time of day.
    Sky,
    /// The lowest battery.
    Battery,
}

impl Effect {
    const NAMES: [(Effect, &str); 15] = [
        (Effect::Solid, "solid"),
        (Effect::Breathing, "breathing"),
        (Effect::Rainbow, "rainbow"),
        (Effect::Device, "device"),
        (Effect::Wave, "wave"),
        (Effect::Aurora, "aurora"),
        (Effect::Campfire, "campfire"),
        (Effect::Ocean, "ocean"),
        (Effect::Storm, "storm"),
        (Effect::Fireflies, "fireflies"),
        (Effect::Comet, "comet"),
        (Effect::Heartbeat, "heartbeat"),
        (Effect::Keys, "keys"),
        (Effect::Sky, "sky"),
        (Effect::Battery, "battery"),
    ];
    /// Those of `scenes` for every light that takes single colours, in the order they are offered.
    /// `Keys` is for keyboards whose keys are known only.
    const DRAWN: [Effect; 10] = [
        Effect::Wave,
        Effect::Aurora,
        Effect::Campfire,
        Effect::Ocean,
        Effect::Storm,
        Effect::Fireflies,
        Effect::Comet,
        Effect::Heartbeat,
        Effect::Sky,
        Effect::Battery,
    ];

    pub fn has_color(self) -> bool {
        matches!(self, Effect::Solid | Effect::Breathing | Effect::Comet | Effect::Heartbeat | Effect::Keys)
    }
}

/// What a light shows. `effect`, `color` and `brightness` are kept while it is off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Look {
    pub on: bool,
    pub effect: Effect,
    /// 0x00BBGGRR, like the rest of the program.
    pub color: u32,
    /// Percent, 1-100.
    pub brightness: u8,
    /// How fast an effect drawn by GearBar moves, in percent of its usual speed.
    pub speed: u8,
    /// A scene with colours of its own shows them in shades of `color`.
    pub tinted: bool,
}

impl Look {
    /// A light not changed in GearBar yet.
    pub const UNTOUCHED: Look = Look { on: true, effect: Effect::Device, color: 0x00FF_FFFF, brightness: 100, speed: 100, tinted: false };
    pub const SLOWEST: u8 = 25;
    pub const FASTEST: u8 = 200;

    /// Whether GearBar shows something: also "off" is its doing.
    fn shown(&self) -> bool {
        !self.on || self.effect != Effect::Device
    }

    /// Whether a scene shows the picked colour instead of its own ones.
    pub fn is_tinted(&self) -> bool {
        self.tinted && self.effect.takes_tint()
    }

    /// Whether the picked colour is seen.
    pub fn shows_color(&self) -> bool {
        self.effect.has_color() || self.is_tinted()
    }

    /// What stays on the light of a drawn effect when GearBar closes.
    fn left(&self) -> Look {
        Look {
            effect: Effect::Solid,
            color: if self.is_tinted() { self.color } else { self.effect.still(self.color) },
            speed: 100,
            tinted: false,
            ..*self
        }
    }

    pub fn rgb(&self) -> [u8; 3] {
        [self.color as u8, (self.color >> 8) as u8, (self.color >> 16) as u8]
    }

    /// The colour with the brightness worked in (black while off), for devices without a
    /// brightness of their own.
    pub fn dimmed(&self) -> [u8; 3] {
        let level = if self.on { u32::from(self.brightness) } else { 0 };
        self.rgb().map(|c| ((u32::from(c) * level + 50) / 100) as u8)
    }

    /// The brightness as 0-`max` (0 while off, at least 1 while on).
    pub fn level(&self, max: u8) -> u8 {
        if self.on { ((u32::from(self.brightness) * u32::from(max) + 50) / 100).max(1) as u8 } else { 0 }
    }

    pub fn to_json(&self) -> Value {
        let effect = Effect::NAMES.iter().find(|(e, _)| *e == self.effect).map_or("solid", |(_, name)| *name);
        json!({ "on": self.on, "effect": effect, "color": self.color, "brightness": self.brightness, "speed": self.speed, "tinted": self.tinted })
    }

    pub fn from_json(value: &Value) -> Option<Look> {
        let effect = value["effect"].as_str()?;
        Some(Look {
            on: value["on"].as_bool()?,
            effect: Effect::NAMES.iter().find(|(_, name)| *name == effect)?.0,
            color: value["color"].as_u64()? as u32 & 0x00FF_FFFF,
            brightness: value["brightness"].as_u64()?.clamp(1, 100) as u8,
            speed: value["speed"].as_u64().map_or(100, |speed| speed.clamp(Look::SLOWEST.into(), Look::FASTEST.into()) as u8),
            tinted: value["tinted"].as_bool().unwrap_or(false),
        })
    }
}

/// Something to say about a light instead of its look.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Note {
    #[default]
    None,
    /// The device sleeps: the look is shown once a look around for lights finds it awake.
    Asleep,
    /// Another program (its maker's) painted over the look.
    Overridden,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    All,
    Device(DeviceKind),
    /// Motherboards, fan and strip hubs.
    Case,
}

/// A light as the windows show it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Light {
    pub key: String,
    pub name: String,
    pub kind: Kind,
    pub effects: Vec<Effect>,
    pub look: Look,
    pub note: Note,
    /// Its own lighting is still there after switching it off and on.
    pub own_back: bool,
}

/// Chosen looks by light.
pub type Looks = BTreeMap<String, Look>;

/// One change made by the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edit {
    Power(bool),
    Brightness(u8),
    Color(u32),
    /// Only where GearBar draws the effect.
    Speed(u8),
    /// A scene goes back to its own colours.
    OwnColors,
    Effect(Effect),
}

fn edited(light: &Light, edit: Edit) -> Look {
    let mut look = light.look;
    look.on = edit != Edit::Power(false);
    match edit {
        // Its own lighting is gone: something has to light up.
        Edit::Power(true) if !light.look.on && look.effect == Effect::Device && !light.own_back => look.effect = Effect::Solid,
        Edit::Power(_) => return look,
        Edit::Brightness(level) => look.brightness = level.clamp(1, 100),
        Edit::Color(color) => (look.color, look.tinted) = (color & 0x00FF_FFFF, look.effect.takes_tint()),
        Edit::Speed(speed) if look.effect.is_drawn() => look.speed = speed.clamp(Look::SLOWEST, Look::FASTEST),
        Edit::Speed(_) => return light.look,
        Edit::OwnColors if look.is_tinted() => look.tinted = false,
        Edit::OwnColors => return light.look,
        // Another scene starts in its own colours.
        Edit::Effect(effect) if light.effects.contains(&effect) => {
            look.tinted &= effect == look.effect;
            look.effect = effect;
        }
        Edit::Effect(_) => return light.look,
    }
    // A brightness or colour picked for a light that shows its own lighting takes it over.
    let shows_it = match edit {
        Edit::Color(_) => look.shows_color(),
        Edit::Brightness(_) => look.effect != Effect::Device,
        _ => true,
    };
    if !shows_it {
        look.effect = Effect::Solid;
    }
    look
}

/// Applies `edit` to the light `key` (`ALL`: to every light) and returns the looks to show.
pub fn edit(lights: &mut [Light], key: &str, edit: Edit) -> Looks {
    let mut looks = Looks::new();
    for light in lights.iter_mut().filter(|light| key == ALL || light.key == key) {
        let look = edited(light, edit);
        // The same effect again still counts: another program may have changed the light.
        if look != light.look || matches!(edit, Edit::Effect(effect) if light.effects.contains(&effect)) {
            light.look = look;
            light.note = Note::None;
            looks.insert(light.key.clone(), look);
        }
    }
    looks
}

/// The row that changes every light, from two lights on.
pub fn all_row(lights: &[Light]) -> Option<Light> {
    if lights.len() < 2 {
        return None;
    }
    let lit: Vec<&Light> = lights.iter().filter(|light| light.look.on).collect();
    let shown = if lit.is_empty() { lights.iter().collect() } else { lit.clone() };
    let first = shown[0].look;
    let same = |same: &dyn Fn(&Look) -> bool| shown.iter().all(|light| same(&light.look));
    Some(Light {
        key: ALL.into(),
        name: String::new(),
        kind: Kind::All,
        effects: [Effect::Solid, Effect::Breathing, Effect::Rainbow]
            .into_iter()
            .chain(Effect::DRAWN)
            .chain([Effect::Keys])
            .filter(|effect| lights.iter().any(|light| light.effects.contains(effect)))
            .collect(),
        look: Look {
            on: !lit.is_empty(),
            // Mixed effects mark none of the buttons.
            effect: if same(&|look| look.effect == first.effect) { first.effect } else { Effect::Device },
            color: if same(&|look| look.color == first.color) { first.color } else { Look::UNTOUCHED.color },
            brightness: shown.iter().map(|light| light.look.brightness).max().unwrap_or(100),
            speed: first.speed,
            tinted: same(&|look| look.is_tinted() == first.is_tinted()) && first.is_tinted(),
        },
        note: Note::None,
        own_back: true,
    })
}

/// The pure colour at `hue` (0-359).
pub fn hue_color(hue: u16) -> u32 {
    let h = u32::from(hue % 360);
    let ramp = |x: u32| (x * 255 + 30) / 60;
    let (up, down) = (ramp(h % 60), ramp(60 - h % 60));
    let (r, g, b) = match h / 60 {
        0 => (255, up, 0),
        1 => (down, 255, 0),
        2 => (0, 255, up),
        3 => (0, down, 255),
        4 => (up, 0, 255),
        _ => (255, 0, down),
    };
    r | g << 8 | b << 16
}

/// The hue of a colour; None for greys.
pub fn color_hue(color: u32) -> Option<u16> {
    let [r, g, b] = [color & 0xFF, color >> 8 & 0xFF, color >> 16 & 0xFF].map(|c| c as i32);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let span = max - min;
    if span == 0 {
        return None;
    }
    let part = |a: i32, b: i32| ((a - b) as f32 * 60.0 / span as f32).round() as i32;
    let hue = if max == r {
        part(g, b)
    } else if max == g {
        120 + part(b, r)
    } else {
        240 + part(r, g)
    };
    Some(hue.rem_euclid(360) as u16)
}

/// Lights for `--demo` and the tests.
pub fn sample() -> Vec<Light> {
    let light = |key: &str, name: &str, kind, look, own: bool| Light {
        key: key.into(),
        name: name.into(),
        kind,
        effects: [Effect::Solid, Effect::Breathing, Effect::Rainbow]
            .into_iter()
            .chain(own.then_some(Effect::Device))
            .chain(Effect::DRAWN)
            .chain((kind == Kind::Device(DeviceKind::Keyboard)).then_some(Effect::Keys))
            .collect(),
        look,
        note: Note::None,
        own_back: true,
    };
    let look = Look { on: true, effect: Effect::Solid, color: 0x00FF_8000, brightness: 60, speed: 100, tinted: false };
    vec![
        light("light:keyboard", "Razer BlackWidow V4 Pro", Kind::Device(DeviceKind::Keyboard), look, false),
        light("light:mouse", "Razer Basilisk V3 Pro", Kind::Device(DeviceKind::Mouse), look, false),
        light("light:case", "B850M EAGLE WIFI7", Kind::Case, Look { effect: Effect::Rainbow, brightness: 80, ..look }, true),
    ]
}

// ---- drivers -----------------------------------------------------------------------------------

/// A light a driver found, with what the driver needs to reach it.
#[derive(Clone, Debug)]
struct Target {
    key: String,
    name: String,
    kind: Kind,
    effects: Vec<Effect>,
    /// The collection to write to.
    coll: HidColl,
    /// The driver's own: transaction id, LED ids, ...
    data: Vec<u8>,
    /// What the light shows now, where that can be read (Windows' lights); None: the look GearBar
    /// chose last.
    current: Option<Look>,
    /// The brightness of its own lighting in percent, where that can be read.
    level: Option<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shown {
    Yes,
    /// Behind its receiver but not answering.
    Asleep,
    Failed,
}

struct Driver {
    /// The lights among the plugged-in collections. Only reads.
    find: fn(&[HidColl]) -> Vec<Target>,
    /// Shows a look. `settled` is false while a slider is still being dragged.
    show: fn(&Target, &Look, settled: bool) -> Shown,
    /// Whether the light still shows what `show` put there; drivers that cannot tell say yes.
    holds: fn(&Target) -> bool,
    /// For lights that lose their look without power: shows it again. Drivers whose devices keep
    /// it, or might save each change, have none or leave out what is saved.
    again: Option<fn(&Target, &Look) -> Shown>,
    /// Nothing tells when the light was off for a while, so its look is shown at every look around.
    blind: fn(&Target) -> bool,
    /// Off only dims the light, so its own lighting is back when it is switched on again. Elsewhere
    /// off paints it black, and only `Effect::Device`, if it has that, undoes it.
    dims: fn(&Target) -> bool,
    /// Lights that take single colours, for the effects GearBar draws. Only used on those whose
    /// `effects` name them.
    open: Option<stage::Open>,
}

/// In order of preference: a device found by one is not offered to the later ones.
/// Drivers after Windows' are for devices without a standard lamp array.
const DRIVERS: &[Driver] = &[
    razer::DRIVER,
    // Before Windows': G HUB can stand between Windows and a Logitech device.
    logitech::DRIVER,
    windows::DRIVER,
    smallones::MATRIX,
    smallones::KRAKEN,
    smallones::DART,
    asus::DRIVER,
    steelseries::DRIVER,
    steelseries::RIVAL_5,
    hubs::DRIVER,
    hubs::SAVING,
    lianli::DRIVER,
];

fn product_of(target: &Target) -> (u16, u16) {
    (target.coll.vid, target.coll.pid)
}

fn plugged(target: &Target, colls: &[HidColl]) -> bool {
    colls.iter().any(|c| c.path == target.coll.path)
}

/// The lights plugged in now; `before` are those of the last time.
fn find_all(colls: &[HidColl], before: &[(usize, Target)]) -> Vec<(usize, Target)> {
    let mut found: Vec<(usize, Target)> = Vec::new();
    for (index, driver) in DRIVERS.iter().enumerate() {
        // A device that does not answer its own driver just now is not handed to a later one.
        let silent = |c: &HidColl| {
            before.iter().any(|(d, t)| *d < index && t.current.is_none() && product_of(t) == (c.vid, c.pid) && plugged(t, colls))
        };
        let free: Vec<HidColl> =
            colls.iter().filter(|c| !silent(c) && !found.iter().any(|(_, t)| product_of(t) == (c.vid, c.pid))).cloned().collect();
        for target in (driver.find)(&free) {
            add(&mut found, index, target);
        }
    }
    sort(&mut found);
    found
}

/// Adds a light unless it is there: a cable and a receiver of one device are one light. Two equal
/// hubs are two, told apart by a number.
fn add(found: &mut Vec<(usize, Target)>, index: usize, mut target: Target) {
    let numbered = |key: &str| key.strip_prefix(target.key.as_str()).is_some_and(|rest| rest.is_empty() || rest.starts_with(" ("));
    let same: Vec<&Target> = found.iter().map(|(_, t)| t).filter(|t| numbered(&t.key)).collect();
    if !same.is_empty() {
        let physical = physical_key(&target.coll);
        if target.kind != Kind::Case || same.iter().any(|t| physical_key(&t.coll) == physical) {
            return;
        }
        let number = format!(" ({})", same.len() + 1);
        target.key.push_str(&number);
        target.name.push_str(&number);
    }
    found.push((index, target));
}

/// Keyboards first, then mice, other devices and the case.
fn sort(targets: &mut [(usize, Target)]) {
    targets.sort_by_key(|(_, target)| match target.kind {
        Kind::Device(DeviceKind::Keyboard) => 0,
        Kind::Device(DeviceKind::Mouse) => 1,
        Kind::Device(_) => 2,
        Kind::All | Kind::Case => 3,
    });
}

/// Lights seen before that did not answer now although their receiver is still plugged in: a
/// sleeping mouse stays in the list, and is shown its look when it wakes up.
fn asleep(before: Vec<(usize, Target)>, found: &[(usize, Target)], colls: &[HidColl]) -> Vec<(usize, Target)> {
    // Found under its own name, or by a driver that comes first.
    let taken = |driver: usize, target: &Target| {
        found.iter().any(|(d, t)| t.key == target.key || (*d < driver && product_of(t) == product_of(target)))
    };
    before.into_iter().filter(|(driver, target)| target.current.is_none() && plugged(target, colls) && !taken(*driver, target)).collect()
}

/// A light's key: by name, so that a device keeps its look on its cable, its receiver and any port.
fn key_of(vid: u16, name: &str) -> String {
    format!("light:{vid:04X}:{}", name.to_lowercase())
}

// ---- worker ------------------------------------------------------------------------------------

/// The lights whose chosen looks are shown once more although they did not go away.
#[derive(Debug, Default, PartialEq, Eq)]
pub enum Again {
    #[default]
    No,
    /// Those of these products (vendor, product), which were off or asleep.
    Only(Vec<(u16, u16)>),
    /// Every light: the PC slept.
    All,
}

impl Again {
    fn and(self, other: Again) -> Again {
        match (self, other) {
            (Again::All, _) | (_, Again::All) => Again::All,
            (Again::No, other) => other,
            (one, Again::No) => one,
            (Again::Only(mut one), Again::Only(two)) => {
                one.extend(two);
                Again::Only(one)
            }
        }
    }

    fn includes(&self, (vid, pid): (u16, u16)) -> bool {
        const LOGITECH: u16 = 0x046D;
        match self {
            Again::No => false,
            Again::All => true,
            // G HUB names a wireless device by another number than its receiver's.
            Again::Only(products) => products.iter().any(|&(v, p)| v == vid && (p == pid || v == LOGITECH)),
        }
    }
}

pub enum Command {
    /// Something was plugged in or out: forgets the lights that are gone at this moment, so that
    /// one that is back before the next look around counts as new. Opens no device.
    Changed,
    /// Look for lights.
    Scan {
        again: Again,
    },
    Show {
        seq: u32,
        looks: Looks,
        settled: bool,
    },
    /// GearBar closes: ends the effects it draws. The results' channel closes when that is done.
    Quit,
}

/// The lights found, as of the change `seq`.
pub struct Found {
    pub seq: u32,
    pub lights: Vec<Light>,
    /// Keys of those whose drawn effect the user ended in Windows' settings.
    pub given: BTreeSet<String>,
}

/// How long after a change to look whether another program painted over it.
const CHECK_AFTER: Duration = Duration::from_secs(4);
/// Between two steps of a dragged slider: Windows and slow devices miss faster ones.
const STEP: Duration = Duration::from_millis(80);

struct Worker {
    chosen: Looks,
    targets: Vec<(usize, Target)>,
    notes: BTreeMap<String, Note>,
    /// Looks still to show on a device that slept.
    waiting: Looks,
    /// The effects drawn now, by light, and their clocks.
    streams: BTreeMap<String, Stream>,
    clocks: Clocks,
    /// Lights whose drawn effect the user ended in Windows' settings: it does not come back by
    /// itself.
    given: BTreeSet<String>,
    seq: u32,
}

/// Starts the worker with the looks chosen earlier; `notify` runs on it after each result.
pub fn start(chosen: Looks, notify: impl Fn() + Send + 'static) -> (Sender<Command>, Receiver<Found>) {
    let (commands, receive) = mpsc::channel();
    let (send, results) = mpsc::channel();
    std::thread::spawn(move || {
        let mut worker = Worker::new(chosen);
        let mut check = false;
        loop {
            // Streams are looked after too: one can end by itself.
            let first = if check || !worker.streams.is_empty() {
                match receive.recv_timeout(CHECK_AFTER) {
                    Ok(command) => Some(command),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            } else {
                match receive.recv() {
                    Ok(command) => Some(command),
                    Err(_) => return,
                }
            };
            let Some(first) = first else {
                let ended = worker.streams.values().any(Stream::taken);
                if ended {
                    worker.scan(&Again::No);
                }
                if std::mem::take(&mut check) && worker.check() || ended {
                    if send.send(worker.found()).is_err() {
                        return;
                    }
                    notify();
                }
                continue;
            };
            // Everything that queued up meanwhile: the newest look of each light counts.
            let (mut scan, mut again, mut looks, mut settled, mut quit) = (false, Again::No, Looks::new(), false, false);
            for command in std::iter::once(first).chain(std::iter::from_fn(|| receive.try_recv().ok())) {
                match command {
                    Command::Changed => worker.forget_unplugged(),
                    Command::Scan { again: a } => (scan, again) = (true, again.and(a)),
                    Command::Show { seq, looks: l, settled: s } => {
                        worker.seq = seq;
                        looks.extend(l);
                        settled |= s;
                    }
                    Command::Quit => quit = true,
                }
            }
            if quit {
                worker.quit();
                return;
            }
            if scan {
                worker.scan(&again);
                // Another program may have started meanwhile, or paint over what was shown again.
                check = true;
            }
            if !looks.is_empty() {
                worker.show(looks, settled);
                check |= settled;
            }
            if scan || settled {
                if send.send(worker.found()).is_err() {
                    return;
                }
                notify();
            } else {
                std::thread::sleep(STEP);
            }
        }
    });
    (commands, results)
}

impl Worker {
    fn new(chosen: Looks) -> Worker {
        Worker {
            chosen,
            targets: Vec::new(),
            notes: BTreeMap::new(),
            waiting: Looks::new(),
            streams: BTreeMap::new(),
            clocks: Clocks::default(),
            given: BTreeSet::new(),
            seq: 0,
        }
    }

    fn forget_unplugged(&mut self) {
        let paths = hid::interface_paths();
        self.targets.retain(|(_, target)| paths.contains(&target.coll.path));
        self.end_lost_streams();
    }

    /// Ends what is drawn on lights that are gone, or are reached another way now.
    fn end_lost_streams(&mut self) {
        let served = |key: &String, stream: &mut Stream| self.targets.iter().any(|(_, t)| t.key == *key && stream.serves(t));
        let lost: Vec<(String, Stream)> = self.streams.extract_if(.., |key, stream| !served(key, stream)).collect();
        for (key, stream) in lost {
            if stream.taken() {
                self.given.insert(key);
            }
            stream.stop();
        }
    }

    /// Draws the chosen effects where that is not done yet: on new lights and at the start, and
    /// afresh on those of `again`.
    fn resume_streams(&mut self, again: &Again) {
        for (driver, target) in &self.targets {
            let Some(look) = self.chosen.get(&target.key).filter(|look| look.on && look.effect.is_drawn()) else { continue };
            // Something else was chosen in Windows' settings: that counts, unless it is only what the
            // light showed before a stream just started.
            let stream = self.streams.get(&target.key);
            let left_by_us = stream.is_none() && target.current == Some(look.left());
            let own = target.current.is_none_or(|now| now.on && now.effect == Effect::Device);
            if self.given.contains(&target.key) || !own && !left_by_us && stream.is_none_or(Stream::drawing) {
                if let Some(stream) = self.streams.remove(&target.key) {
                    self.given.insert(target.key.clone());
                    stream.abandon();
                }
                continue;
            }
            if again.includes(product_of(target))
                && let Some(stream) = self.streams.remove(&target.key)
            {
                stream.stop();
            }
            if !self.streams.contains_key(&target.key)
                && target.effects.contains(&look.effect)
                && let Some(open) = DRIVERS[*driver].open
            {
                let ahead = self.clocks.ahead(&target.key, look);
                self.streams.insert(target.key.clone(), Stream::start(target, open, *look, ahead));
            }
        }
    }

    /// Without GearBar nothing moves: a drawn effect leaves one colour.
    fn quit(&mut self) {
        for stream in self.streams.values() {
            stream.stop_soon();
        }
        for (key, stream) in std::mem::take(&mut self.streams) {
            let taken = stream.taken();
            stream.stop();
            if taken {
                continue;
            }
            let target = self.targets.iter().find(|(_, target)| target.key == key);
            if let (Some((driver, target)), Some(look)) = (target, self.chosen.get(&key)) {
                (DRIVERS[*driver].show)(target, &look.left(), true);
            }
        }
    }

    fn scan(&mut self, again: &Again) {
        let colls = device::all_collections();
        let found = find_all(&colls, &self.targets);
        let before = std::mem::replace(&mut self.targets, found);
        // One that slept, or that another driver had, needs its look shown.
        let known: Vec<(usize, String)> = before
            .iter()
            .filter(|(_, target)| self.notes.get(&target.key) != Some(&Note::Asleep))
            .map(|(driver, target)| (*driver, target.key.clone()))
            .collect();
        for (_, target) in &self.targets {
            // It answers, so it is awake.
            if self.notes.get(&target.key) == Some(&Note::Asleep) {
                self.notes.remove(&target.key);
            }
        }
        let looks = std::mem::take(&mut self.waiting);
        let mut lost = Looks::new();
        for (driver, target) in &self.targets {
            let new = !known.contains(&(*driver, target.key.clone()));
            if (new || again.includes(product_of(target)) || (DRIVERS[*driver].blind)(target))
                && !looks.contains_key(&target.key)
                && let Some(look) = self.chosen.get(&target.key).filter(|look| look.shown() && !(look.on && look.effect.is_drawn()))
            {
                lost.insert(target.key.clone(), *look);
            }
        }
        for (driver, target) in asleep(before, &self.targets, &colls) {
            self.notes.insert(target.key.clone(), Note::Asleep);
            self.targets.push((driver, target));
        }
        sort(&mut self.targets);
        self.end_lost_streams();
        self.resume_streams(again);
        self.show(looks, true);
        for (key, look) in lost {
            let driver = self.targets.iter().find(|(_, target)| target.key == key).map(|(driver, _)| &DRIVERS[*driver]);
            if let Some(again) = driver.and_then(|driver| driver.again) {
                self.put(Looks::from([(key, look)]), true, |_, target| again(target, &look));
            }
        }
    }

    fn show(&mut self, looks: Looks, settled: bool) {
        for (key, look) in looks {
            self.put(Looks::from([(key, look)]), settled, |driver, target| (driver.show)(target, &look, settled));
        }
    }

    fn put(&mut self, looks: Looks, settled: bool, run: impl Fn(&Driver, &Target) -> Shown) {
        for (key, look) in looks {
            self.chosen.insert(key.clone(), look);
            self.given.remove(&key);
            let Some((driver, target)) = self.targets.iter_mut().find(|(_, target)| target.key == key) else {
                self.waiting.insert(key, look);
                continue;
            };
            let driver = &DRIVERS[*driver];
            let drawn = look.on && look.effect.is_drawn();
            let open = driver.open.filter(|_| target.effects.contains(&look.effect));
            let ahead = if drawn { self.clocks.ahead(&key, &look) } else { 0.0 };
            let shown = match (drawn, open, self.streams.remove(&key)) {
                (true, Some(_), Some(stream)) if stream.serves(target) => {
                    stream.change(look, ahead);
                    self.streams.insert(key.clone(), stream);
                    Shown::Yes
                }
                (true, Some(open), stream) => {
                    if let Some(stream) = stream {
                        stream.stop();
                    }
                    self.streams.insert(key.clone(), Stream::start(target, open, look, ahead));
                    Shown::Yes
                }
                (true, None, _) => Shown::Failed,
                (false, _, stream) => {
                    // Its last picture must not come after the look.
                    if let Some(stream) = stream {
                        stream.stop();
                        // It would stay for good on a device that cannot be told to show its own.
                        if look.effect == Effect::Device && !target.effects.contains(&Effect::Device) {
                            let effects = [Effect::Rainbow, Effect::Solid];
                            let effect = effects.into_iter().find(|effect| target.effects.contains(effect)).unwrap_or(Effect::Solid);
                            (driver.show)(target, &Look { on: true, effect, ..look }, settled);
                        }
                    }
                    run(driver, target)
                }
            };
            let note = match shown {
                Shown::Asleep => {
                    self.waiting.insert(key.clone(), look);
                    Note::Asleep
                }
                // Tried once more at the next look around.
                Shown::Failed if settled && driver.again.is_some() => {
                    self.waiting.insert(key.clone(), look);
                    Note::None
                }
                Shown::Yes | Shown::Failed => {
                    self.waiting.remove(&key);
                    Note::None
                }
            };
            if shown == Shown::Yes && target.current.is_some() {
                target.current = Some(look);
            }
            self.notes.insert(key, note);
        }
    }

    /// Notes the lights another program painted over; true when a note changed.
    fn check(&mut self) -> bool {
        let mut changed = false;
        for (driver, target) in &self.targets {
            // A light drawn on is repainted all the time.
            let chosen =
                self.chosen.get(&target.key).is_some_and(|look| look.on && look.shown()) && !self.streams.contains_key(&target.key);
            let note = self.notes.entry(target.key.clone()).or_default();
            if chosen && *note != Note::Asleep && !(DRIVERS[*driver].holds)(target) && *note != Note::Overridden {
                *note = Note::Overridden;
                changed = true;
            }
        }
        changed
    }

    fn found(&self) -> Found {
        let lights = self
            .targets
            .iter()
            .map(|(driver, target)| {
                let chosen = self.chosen.get(&target.key).copied();
                let look = match target.current.filter(|_| !self.streams.contains_key(&target.key)) {
                    // Off tells nothing about the look to come back to.
                    Some(now) if !now.on => Look { on: false, ..chosen.unwrap_or(now) },
                    Some(now) => now,
                    None => chosen.unwrap_or(Look { brightness: target.level.unwrap_or(100).clamp(1, 100), ..Look::UNTOUCHED }),
                };
                Light {
                    key: target.key.clone(),
                    name: target.name.clone(),
                    kind: target.kind,
                    effects: target.effects.clone(),
                    look,
                    note: self.notes.get(&target.key).copied().unwrap_or_default(),
                    own_back: target.effects.contains(&Effect::Device) || (DRIVERS[*driver].dims)(target),
                }
            })
            .collect();
        Found { seq: self.seq, lights, given: self.given.clone() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_light_is_edited() {
        let mut lights = sample();
        let looks = edit(&mut lights, "light:mouse", Edit::Brightness(25));
        assert_eq!(looks.len(), 1);
        assert_eq!((lights[1].look.brightness, lights[0].look.brightness), (25, 60));
        // A colour ends the rainbow; an effect the light does not have changes nothing.
        edit(&mut lights, "light:case", Edit::Color(0x0000_00FF));
        assert_eq!((lights[2].look.effect, lights[2].look.color), (Effect::Solid, 0x0000_00FF));
        assert!(edit(&mut lights, "light:mouse", Edit::Effect(Effect::Device)).is_empty());
        // Off keeps the look, and any other change switches on again.
        edit(&mut lights, "light:case", Edit::Power(false));
        assert_eq!(
            lights[2].look,
            Look { on: false, effect: Effect::Solid, color: 0x0000_00FF, brightness: 80, speed: 100, tinted: false }
        );
        edit(&mut lights, "light:case", Edit::Brightness(0));
        assert_eq!(lights[2].look, Look { on: true, effect: Effect::Solid, color: 0x0000_00FF, brightness: 1, speed: 100, tinted: false });
    }

    #[test]
    fn scenes_take_a_colour_and_give_it_back() {
        let mut lights = sample();
        let key = "light:mouse";
        edit(&mut lights, key, Edit::Effect(Effect::Aurora));
        assert!(!lights[1].look.shows_color());
        edit(&mut lights, key, Edit::Color(0x0000_00FF));
        assert_eq!((lights[1].look.effect, lights[1].look.is_tinted()), (Effect::Aurora, true));
        assert_eq!(lights[1].look.left().color, 0x0000_00FF);
        assert_eq!(Look::from_json(&lights[1].look.to_json()), Some(lights[1].look));
        // The same scene once more keeps it, another one starts in its own colours.
        edit(&mut lights, key, Edit::Effect(Effect::Aurora));
        assert!(lights[1].look.is_tinted());
        edit(&mut lights, key, Edit::OwnColors);
        assert!(!lights[1].look.is_tinted() && edit(&mut lights, key, Edit::OwnColors).is_empty());
        edit(&mut lights, key, Edit::Color(0x0000_FF00));
        edit(&mut lights, key, Edit::Effect(Effect::Ocean));
        assert!(!lights[1].look.is_tinted());
        // One that always shows the colour needs no tint.
        edit(&mut lights, key, Edit::Effect(Effect::Comet));
        edit(&mut lights, key, Edit::Color(0x0000_FF00));
        assert!(!lights[1].look.tinted && lights[1].look.shows_color());
        // Only the keyboard shows key presses.
        assert_eq!(edit(&mut lights, ALL, Edit::Effect(Effect::Keys)).len(), 1);
        assert_eq!(
            Look::from_json(&json!({ "on": true, "effect": "sky", "color": 1, "brightness": 9 })).map(|l| (l.speed, l.tinted)),
            Some((100, false))
        );
    }

    #[test]
    fn brightness_takes_an_untouched_light_over() {
        let mut lights = sample();
        lights[2].look = Look::UNTOUCHED;
        edit(&mut lights, "light:case", Edit::Brightness(40));
        assert_eq!(lights[2].look, Look { on: true, effect: Effect::Solid, color: 0x00FF_FFFF, brightness: 40, speed: 100, tinted: false });
        // But switching it off and on does not.
        lights[2].look = Look::UNTOUCHED;
        edit(&mut lights, "light:case", Edit::Power(false));
        edit(&mut lights, "light:case", Edit::Power(true));
        assert_eq!(lights[2].look, Look::UNTOUCHED);
        // Unless off took its own lighting away.
        lights[2].own_back = false;
        edit(&mut lights, "light:case", Edit::Power(true));
        assert_eq!(lights[2].look, Look::UNTOUCHED);
        edit(&mut lights, "light:case", Edit::Power(false));
        edit(&mut lights, "light:case", Edit::Power(true));
        assert_eq!(lights[2].look, Look { effect: Effect::Solid, ..Look::UNTOUCHED });
    }

    #[test]
    fn all_lights_at_once() {
        let mut lights = sample();
        assert_eq!(all_row(&lights[..1]), None);
        let row = all_row(&lights).unwrap();
        // Mixed effects show none; the brightest counts.
        assert_eq!((row.look.on, row.look.effect, row.look.brightness), (true, Effect::Device, 80));
        assert_eq!(edit(&mut lights, ALL, Edit::Effect(Effect::Solid)).len(), 3);
        assert_eq!(all_row(&lights).unwrap().look.effect, Effect::Solid);
        assert_eq!(edit(&mut lights, ALL, Edit::Power(false)).len(), 3);
        assert!(!all_row(&lights).unwrap().look.on);
        edit(&mut lights, "light:mouse", Edit::Power(true));
        assert!(all_row(&lights).unwrap().look.on);
    }

    #[test]
    fn looks_round_trip_through_the_settings() {
        for (effect, _) in Effect::NAMES {
            let look = Look { on: false, effect, color: 0x0012_3456, brightness: 7, speed: 100, tinted: false };
            assert_eq!(Look::from_json(&look.to_json()), Some(look));
        }
        assert_eq!(Look::from_json(&json!({ "on": true })), None);
        assert_eq!(Look::from_json(&json!({ "on": true, "effect": "later", "color": 0, "brightness": 1 })), None);
    }

    #[test]
    fn levels_and_dimmed_colours() {
        let look = Look { on: true, effect: Effect::Solid, color: 0x0000_80FF, brightness: 50, speed: 100, tinted: false };
        assert_eq!(look.rgb(), [0xFF, 0x80, 0x00]);
        assert_eq!(look.dimmed(), [0x80, 0x40, 0x00]);
        assert_eq!((look.level(255), Look { brightness: 100, ..look }.level(255), Look { brightness: 1, ..look }.level(4)), (128, 255, 1));
        let off = Look { on: false, ..look };
        assert_eq!((off.level(255), off.dimmed()), (0, [0; 3]));
    }

    #[test]
    fn hues_map_both_ways() {
        assert_eq!([0, 60, 120, 180, 240, 300].map(hue_color), [0xFF, 0xFFFF, 0xFF00, 0xFF_FF00, 0xFF_0000, 0xFF_00FF]);
        for hue in 0..360 {
            assert_eq!(color_hue(hue_color(hue)), Some(hue));
        }
        assert_eq!((color_hue(0), color_hue(0x00FF_FFFF)), (None, None));
    }

    fn worker(current: Option<Look>) -> Worker {
        let coll = HidColl::default();
        let target = Target {
            key: "light:test".into(),
            name: "Test".into(),
            kind: Kind::Case,
            effects: vec![Effect::Solid],
            coll,
            data: Vec::new(),
            current,
            level: None,
        };
        Worker { targets: vec![(0, target)], seq: 3, ..Worker::new(Looks::new()) }
    }

    #[test]
    fn found_lights_show_what_is_known() {
        let blue = Look { on: true, effect: Effect::Solid, color: 0x00FF_0000, brightness: 30, speed: 100, tinted: false };
        assert_eq!(worker(None).found().lights[0].look, Look::UNTOUCHED);
        let mut chosen = worker(None);
        chosen.chosen.insert("light:test".into(), blue);
        assert_eq!((chosen.found().seq, chosen.found().lights[0].look), (3, blue));
        // Read from Windows: that counts, but "off" keeps the look chosen before.
        let red = Look { color: 0x0000_00FF, ..blue };
        let mut read = worker(Some(red));
        read.chosen.insert("light:test".into(), blue);
        assert_eq!(read.found().lights[0].look, red);
        read.targets[0].1.current = Some(Look { on: false, brightness: 100, ..red });
        assert_eq!(read.found().lights[0].look, Look { on: false, ..blue });
    }

    #[test]
    fn a_sleeping_device_stays_in_the_list() {
        let target = |driver: usize, path: &str| {
            let mut target = worker(None).targets.remove(0).1;
            target.key = format!("light:{path}");
            target.coll.path = path.into();
            (driver, target)
        };
        let mut windows = target(2, "kept by Windows");
        windows.1.current = Some(Look::UNTOUCHED);
        let before = vec![target(0, "sleeps"), target(0, "unplugged"), target(0, "awake"), windows];
        let colls: Vec<HidColl> =
            ["sleeps", "awake", "kept by Windows"].map(|path| HidColl { path: path.into(), ..HidColl::default() }).into();
        let left = asleep(before, &[target(0, "awake")], &colls);
        assert_eq!(left.iter().map(|(_, t)| t.key.as_str()).collect::<Vec<_>>(), ["light:sleeps"]);
        // A driver that comes first has taken the product over: not listed twice.
        let mut earlier = target(0, "another name");
        earlier.1.coll.pid = 7;
        let mut later = target(3, "sleeps");
        later.1.coll.pid = 7;
        assert!(asleep(vec![later], &[earlier], &colls).is_empty());
    }

    #[test]
    fn equal_hubs_are_numbered_and_one_device_is_listed_once() {
        let target = |path: &str, kind| {
            let mut target = worker(None).targets.remove(0).1;
            (target.key, target.name, target.kind) = ("light:hub".into(), "Hub".into(), kind);
            target.coll.path = path.into();
            target
        };
        let path = |n: u8| format!(r"\\?\hid#vid_0cf2&pid_a102&mi_01#7&{n}a2b3c4d&0&0000#{{4d1e55b2}}");
        let mut found = Vec::new();
        for n in [1, 2, 2, 3] {
            add(&mut found, 0, target(&path(n), Kind::Case));
        }
        let names: Vec<_> = found.iter().map(|(_, t)| (t.key.as_str(), t.name.as_str())).collect();
        assert_eq!(names, [("light:hub", "Hub"), ("light:hub (2)", "Hub (2)"), ("light:hub (3)", "Hub (3)")]);
        // A mouse on its cable and on its receiver.
        let mut found = Vec::new();
        for n in [1, 2] {
            add(&mut found, 0, target(&path(n), Kind::Device(DeviceKind::Mouse)));
        }
        assert_eq!(found.len(), 1);
    }

    #[test]
    fn looks_shown_again_add_up() {
        let mouse = || Again::Only(vec![(0x1532, 0x00AB)]);
        assert_eq!(Again::No.and(mouse()), mouse());
        assert_eq!(mouse().and(Again::No), mouse());
        assert_eq!(mouse().and(Again::All), Again::All);
        let both = mouse().and(Again::Only(vec![(0x046D, 0x4099)]));
        assert!(both.includes((0x1532, 0x00AB)) && !both.includes((0x1532, 0x028D)));
        // G HUB's number for a wireless Logitech device is not its receiver's.
        assert!(both.includes((0x046D, 0xC539)));
        assert!(Again::All.includes((1, 2)) && !Again::No.includes((1, 2)));
    }

    /// Prints the lights of this PC; changes nothing.
    #[test]
    #[ignore]
    fn probe_lights() {
        for (driver, target) in find_all(&device::all_collections(), &[]) {
            println!(
                "driver {driver}: {} | {} | {:?} | {:?} | {:02X?} | {:?}",
                target.key, target.name, target.kind, target.effects, target.data, target.current
            );
        }
    }
}
