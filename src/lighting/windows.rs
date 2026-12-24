//! Windows' "Dynamic Lighting": every device with the standard HID lamp array (usage page 59) -
//! many motherboards (case fans, strips), keyboards and hubs, whatever their maker.
//!
//! Windows draws the effects and keeps them, also without GearBar. An unpackaged program in the
//! background is not given the lamps themselves, but Windows follows the settings its own page
//! (Settings > Personalisation > Dynamic Lighting) writes, at once:
//!
//!   HKCU\Software\Microsoft\Lighting                      AmbientLightingEnabled: the main switch
//!   HKCU\Software\Microsoft\Lighting\Devices\<path>       per device, <path> without `\\?\`
//!       AmbientLightingEnabled  0: the device's own lighting (or its maker's program)
//!       EffectType              0 one colour, 1 breathing, 2 rainbow, 4 wave, 5 wheel, 6 gradient
//!       EffectMode, Speed       variants of the effect
//!       Color                   0xAABBGGRR
//!       UseSystemAccentColor    1: the accent colour instead of Color
//!       Brightness              0-100
//!
//! The effects GearBar draws go to the lamps directly, with the standard's own feature reports
//! (HID usage tables, HUTRR84; report IDs differ and are looked up by usage). Windows leaves a
//! device alone whose AmbientLightingEnabled is 0. Nothing of it is kept by the device.
//!
//!   02 attributes      [1] lamps, u16; [3] width, [7] height, [11] depth, [15] kind, [19] least interval in us
//!   20 lamp request    [1] lamp, u16: the next response is about this one, then the ones after it
//!   22 lamp response   [1] lamp, u16; [3] x, [7] y; [23] levels of R, G, B, I; [27] takes colours;
//!                      [28] its key (HID usage)
//!   50 multi update    [1] lamps in it, 1-8; [2] 1: show; [3] their numbers, u16; [19] R G B I each
//!   70 control         [1] 0: the program sets the lamps; 1: the device does
//!
//! Checked on a Gigabyte B850M EAGLE WIFI7 (048D:5711).
use std::time::{Duration, Instant};

use super::scenes::{self, Lamp};
use super::stage::Painter;
use super::{Driver, Effect, Kind, Look, Shown, Target, key_of, keys};
use crate::device::DeviceKind;
use crate::drivers::razer::clean_name;
use crate::hid::{self, HidColl, HidDev};
use crate::util::{guess_kind, motherboard_name, reg_get_dword, reg_set_dword};

pub(super) const DRIVER: Driver = Driver { find, show, holds: |_| true, again: None, blind: |_| false, dims: |_| false, open: Some(open) };

const ROOT: &str = "Software\\Microsoft\\Lighting";
const ACCENT: &str = "Software\\Microsoft\\Windows\\DWM";
/// ITE, whose lighting chips sit on motherboards.
const ITE: u16 = 0x048D;
const RAZER: u16 = 0x1532;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Stored {
    enabled: u32,
    effect: u32,
    accent: u32,
    /// The accent colour while the light follows it.
    color: u32,
    brightness: u32,
}

fn settings_of(path: &str) -> String {
    format!("{ROOT}\\Devices\\{}", path.trim_start_matches("\\\\?\\"))
}

/// None: Windows has not taken this device in.
fn stored(subkey: &str) -> Option<Stored> {
    let value = |name: &str, missing: u32| reg_get_dword(subkey, name).unwrap_or(missing);
    let accent = value("UseSystemAccentColor", 0);
    // The accent colour is stored in the same order, 0xAABBGGRR.
    let color = if accent != 0 { reg_get_dword(ACCENT, "AccentColor") } else { None };
    Some(Stored {
        enabled: reg_get_dword(subkey, "AmbientLightingEnabled")?,
        effect: value("EffectType", 0),
        accent,
        color: color.unwrap_or_else(|| value("Color", 0xFFFF_FFFF)),
        brightness: value("Brightness", 100),
    })
}

fn look_of(s: Stored) -> Look {
    let brightness = s.brightness.min(100) as u8;
    Look {
        on: s.enabled == 0 || brightness > 0,
        effect: match (s.enabled, s.effect) {
            (0, _) => Effect::Device,
            (_, 0) => Effect::Solid,
            (_, 1) => Effect::Breathing,
            _ => Effect::Rainbow,
        },
        color: s.color & 0x00FF_FFFF,
        brightness: if brightness == 0 { 100 } else { brightness },
        ..Look::UNTOUCHED
    }
}

/// What to write for `look`, in order and without what is there already. The switch comes last,
/// so that the device lights up with the look complete.
fn changes(now: Stored, look: &Look) -> Vec<(&'static str, u32)> {
    if look.on && look.effect == Effect::Device {
        // The switch first here: the light must not flash up in the old colour.
        let mut list = Vec::new();
        if now.enabled != 0 {
            list.push(("AmbientLightingEnabled", 0));
        }
        if now.brightness == 0 {
            list.push(("Brightness", u32::from(look.level(100))));
        }
        return list;
    }
    let mut list = Vec::new();
    if look.on {
        let effect = match look.effect {
            Effect::Breathing => 1,
            Effect::Rainbow => 2,
            _ => 0,
        };
        // A light that follows the accent colour goes on doing so until another colour is picked.
        if look.effect.has_color() && now.color & 0x00FF_FFFF != look.color {
            list.push(("Color", 0xFF00_0000 | look.color));
            if now.accent != 0 {
                list.push(("UseSystemAccentColor", 0));
            }
        }
        // Windows' other moving effects count as the rainbow and stay what they are.
        if look_of(Stored { enabled: 1, ..now }).effect != look.effect {
            list.extend([("EffectType", effect), ("EffectMode", 0)]);
        }
    }
    let brightness = u32::from(look.level(100));
    if now.brightness != brightness {
        list.push(("Brightness", brightness));
    }
    if now.enabled != 1 {
        list.push(("AmbientLightingEnabled", 1));
    }
    list
}

fn find(colls: &[HidColl]) -> Vec<Target> {
    // Switched off for all of Windows: its settings would change nothing.
    if reg_get_dword(ROOT, "AmbientLightingEnabled") == Some(0) {
        return Vec::new();
    }
    colls
        .iter()
        .filter(|c| c.page() == 0x59 && c.usage() == 1)
        .filter_map(|c| {
            let current = look_of(stored(&settings_of(&c.path))?);
            let product = hid::product_string(c);
            let name = match motherboard_name().filter(|_| c.vid == ITE) {
                Some(board) => board,
                None if product.is_empty() => format!("{:04X}:{:04X}", c.vid, c.pid),
                // The name its own driver would give it.
                None if c.vid == RAZER => clean_name(product),
                None => product,
            };
            let mut kind = match guess_kind(&name) {
                // "RGB Controller" is a hub, not a gamepad.
                DeviceKind::Other | DeviceKind::Gamepad => Kind::Case,
                known => Kind::Device(known),
            };
            let mut effects = vec![Effect::Solid, Effect::Breathing, Effect::Rainbow, Effect::Device];
            let reports = Reports::of(c);
            if reports.is_some() {
                effects.extend(Effect::DRAWN);
                if reports.is_some_and(|reports| has_keys(c, &reports)) {
                    effects.push(Effect::Keys);
                    // It said so itself, whatever its name.
                    kind = Kind::Device(DeviceKind::Keyboard);
                }
            }
            Some(Target {
                key: key_of(c.vid, &name),
                name,
                kind,
                effects,
                coll: c.clone(),
                data: reports.map_or(Vec::new(), |r| vec![r.attributes, r.request, r.response, r.update, r.control]),
                current: Some(current),
                level: None,
            })
        })
        .collect()
}

fn show(target: &Target, look: &Look, _settled: bool) -> Shown {
    let subkey = settings_of(&target.coll.path);
    let Some(now) = stored(&subkey) else { return Shown::Failed };
    let written = changes(now, look).into_iter().all(|(name, value)| reg_set_dword(&subkey, name, value));
    if written { Shown::Yes } else { Shown::Failed }
}

// ---- single lamps ------------------------------------------------------------------------------

/// The report IDs of a lamp array.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Reports {
    attributes: u8,
    request: u8,
    response: u8,
    update: u8,
    control: u8,
}

/// Lamps in one update report, and its size.
const LAMPS: usize = 8;
const UPDATE_LEN: usize = 51;
/// More than any real device has.
const MAX_LAMPS: u16 = 1024;

impl Reports {
    fn of(c: &HidColl) -> Option<Reports> {
        // The largest report of the standard's layout; anything else is laid out another way.
        if usize::from(c.feat_len()) != UPDATE_LEN {
            return None;
        }
        Reports::among(&hid::feature_reports(c))
    }

    fn among(reports: &[(u16, u8)]) -> Option<Reports> {
        let id = |usage: u16| reports.iter().find(|(u, _)| *u == usage).map(|(_, id)| *id);
        Some(Reports { attributes: id(0x02)?, request: id(0x20)?, response: id(0x22)?, update: id(0x50)?, control: id(0x70)? })
    }
}

fn word(report: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([report[at], report[at + 1], report[at + 2], report[at + 3]])
}

/// The highest red, green, blue and intensity a lamp takes: a report with more in it is ignored as
/// a whole. A lamp of a fixed colour only has the intensity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Levels {
    most: [u8; 4],
    coloured: bool,
}

impl Levels {
    const FULL: Levels = Levels { most: [255; 4], coloured: true };

    fn told(lamp: &[u8]) -> Levels {
        Levels { most: [lamp[23], lamp[24], lamp[25], lamp[26]], coloured: lamp[27] != 0 }
    }

    /// `rgb` as this lamp takes it.
    fn fit(self, rgb: [u8; 3]) -> [u8; 4] {
        let part = |c: u8, most: u8| ((u32::from(c) * u32::from(most) + 127) / 255) as u8;
        let [red, green, blue, light] = self.most;
        if self.coloured {
            [part(rgb[0], red), part(rgb[1], green), part(rgb[2], blue), light]
        } else {
            [0, 0, 0, part(rgb.into_iter().max().unwrap_or(0), light)]
        }
    }
}

/// The device is told this often that GearBar sets its lamps: Windows hands it back to itself when
/// a program that used it closes.
const HOLD: Duration = Duration::from_secs(2);

/// Whether it is a keyboard with a lamp for each key that tells which lamp is whose: two in its
/// middle are asked.
fn has_keys(c: &HidColl, reports: &Reports) -> bool {
    const KEYBOARD: u32 = 1;
    let Some(device) = HidDev::open_feature_only(c) else { return false };
    let Some(about) = device.get_feature(reports.attributes) else { return false };
    let count = u16::from_le_bytes([about[1], about[2]]);
    if word(&about, 15) != KEYBOARD || !(keys::LAMPS..=MAX_LAMPS).contains(&count) {
        return false;
    }
    [count / 2, count / 3].into_iter().any(|lamp| {
        let [low, high] = lamp.to_le_bytes();
        device.set_feature_strict(&[reports.request, low, high])
            && device.get_feature(reports.response).is_some_and(|lamp| lamp.get(28).is_some_and(|&key| key != 0))
    })
}

struct Array {
    device: HidDev,
    reports: Reports,
    lamps: Vec<Lamp>,
    levels: Vec<Levels>,
    pace: Duration,
    /// Its settings in the registry.
    subkey: String,
    /// What was sent last, and how many pictures were sent whole: the first after taking over can
    /// get lost.
    shown: Vec<[u8; 4]>,
    whole: u8,
    held: Instant,
}

fn open(target: &Target) -> Option<Box<dyn Painter>> {
    let &[attributes, request, response, update, control] = &target.data[..] else { return None };
    let reports = Reports { attributes, request, response, update, control };
    let device = HidDev::open_feature_only(&target.coll)?;
    let about = device.get_feature(attributes)?;
    let count = u16::from_le_bytes([about[1], about[2]]);
    if !(1..=MAX_LAMPS).contains(&count) {
        return None;
    }
    let (lamps, levels) = lamps(&device, &reports, count, scenes::place(target.kind));
    // Windows lets go first, or both would draw.
    let subkey = settings_of(&target.coll.path);
    if stored(&subkey)?.enabled != 0 {
        if !reg_set_dword(&subkey, "AmbientLightingEnabled", 0) {
            return None;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    if !device.set_feature_strict(&[control, 0]) {
        return None;
    }
    // Devices lose what comes sooner.
    std::thread::sleep(Duration::from_millis(80));
    // Three milliseconds a report; some devices claim to be faster than they are.
    let sending = Duration::from_millis(4 * u64::from(count).div_ceil(LAMPS as u64));
    let pace = Duration::from_micros(u64::from(word(&about, 19)).min(200_000)).max(Duration::from_millis(40)).max(sending * 3 / 2);
    Some(Box::new(Array { device, reports, lamps, levels, pace, subkey, shown: Vec::new(), whole: 0, held: Instant::now() }))
}

/// Where the lamps are on the desk and what they take, from what the device tells about each;
/// evenly spread if it does not.
fn lamps(device: &HidDev, reports: &Reports, count: u16, (left, width): (f64, f64)) -> (Vec<Lamp>, Vec<Levels>) {
    let spread = |i: u16| Lamp::at(left + width * (f64::from(i) + 0.5) / f64::from(count), scenes::MIDDLE);
    let mut lamps: Vec<Lamp> = (0..count).map(spread).collect();
    let number = |lamp: &[u8]| usize::from(u16::from_le_bytes([lamp[1], lamp[2]]));
    let request = |lamp: u16| {
        let [low, high] = lamp.to_le_bytes();
        device.set_feature_strict(&[reports.request, low, high])
    };
    let answer = || device.get_feature(reports.response).filter(|lamp| lamp.len() > 27);
    let mut told: Vec<Option<Vec<u8>>> = vec![None; usize::from(count)];
    // Each answer is about the lamp after the last one.
    if request(0) {
        for lamp in (0..count).map_while(|_| answer()) {
            if let Some(slot) = told.get_mut(number(&lamp)) {
                *slot = Some(lamp);
            }
        }
    }
    // Another program's questions can get between: the missing ones once more, by number.
    if told.iter().any(Option::is_some) {
        for lamp in 0..count {
            let slot = &mut told[usize::from(lamp)];
            if slot.is_none() && request(lamp) {
                *slot = answer().filter(|told| number(told) == usize::from(lamp));
            }
        }
    }
    let levels = told.iter().map(|lamp| lamp.as_deref().map_or(Levels::FULL, Levels::told)).collect();
    for (lamp, told) in lamps.iter_mut().zip(&told) {
        lamp.key = told.as_ref().and_then(|told| told.get(28)).map_or(0, |&key| keys::named(key));
    }
    let place = |lamp: Vec<u8>| (f64::from(word(&lamp, 3) as i32), f64::from(word(&lamp, 7) as i32));
    let Some(told) = told.into_iter().map(|lamp| lamp.map(place)).collect::<Option<Vec<(f64, f64)>>>() else {
        return (lamps, levels);
    };
    let range = |values: &dyn Fn(&(f64, f64)) -> f64| {
        told.iter().map(values).fold((f64::MAX, f64::MIN), |(low, high), v| (low.min(v), high.max(v)))
    };
    let (x, y) = (range(&|p| p.0), range(&|p| p.1));
    let part = |v: f64, (low, high): (f64, f64)| if high > low { (v - low) / (high - low) } else { 0.5 };
    for (lamp, place) in lamps.iter_mut().zip(&told) {
        (lamp.x, lamp.y) = (left + width * part(place.0, x), 0.5 * part(place.1, y));
    }
    (lamps, levels)
}

/// Update reports for the lamps `changed`; the last one shows them all.
fn updates(id: u8, colours: &[[u8; 4]], changed: &[u16]) -> Vec<Vec<u8>> {
    let last = changed.len().div_ceil(LAMPS);
    let report = |(i, lamps): (usize, &[u16])| {
        let mut report = vec![0u8; UPDATE_LEN];
        (report[0], report[1], report[2]) = (id, lamps.len() as u8, u8::from(i + 1 == last));
        for (slot, &lamp) in lamps.iter().enumerate() {
            report[3 + 2 * slot..][..2].copy_from_slice(&lamp.to_le_bytes());
            report[19 + 4 * slot..][..4].copy_from_slice(&colours[usize::from(lamp)]);
        }
        report
    };
    changed.chunks(LAMPS).enumerate().map(report).collect()
}

impl Painter for Array {
    fn lamps(&self) -> &[Lamp] {
        &self.lamps
    }

    fn pace(&self) -> Duration {
        self.pace
    }

    fn paint(&mut self, colours: &[[u8; 3]], look: &Look) -> Shown {
        let level = u32::from(look.level(100));
        let dimmed = |rgb: &[u8; 3]| rgb.map(|c| ((u32::from(c) * level + 50) / 100) as u8);
        let colours: Vec<[u8; 4]> = colours.iter().zip(&self.levels).map(|(rgb, levels)| levels.fit(dimmed(rgb))).collect();
        if self.held.elapsed() > HOLD {
            if !self.device.set_feature_strict(&[self.reports.control, 0]) {
                return Shown::Failed;
            }
            (self.held, self.whole) = (Instant::now(), 0);
        }
        // An unchanged picture comes when the light may have lost it: then it is sent whole too.
        let whole = self.whole < 3 || self.shown.len() != colours.len() || self.shown == colours;
        let changed: Vec<u16> = (0..colours.len()).filter(|&i| whole || self.shown[i] != colours[i]).map(|i| i as u16).collect();
        self.whole = if whole { (self.whole + 1).min(3) } else { self.whole };
        let sent = updates(self.reports.update, &colours, &changed).iter().all(|report| self.device.set_feature_strict(report));
        self.shown = colours;
        if sent { Shown::Yes } else { Shown::Failed }
    }

    /// Switched on again in Windows' settings: Windows draws on it now.
    fn taken(&self) -> bool {
        stored(&self.subkey).is_some_and(|now| now.enabled != 0)
    }

    fn leave(&mut self) {
        self.device.set_feature_strict(&[self.reports.control, 1]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A device Windows drives with the accent colour, and one left to itself.
    const ACCENT: Stored = Stored { enabled: 1, effect: 0, accent: 1, color: 0xFFD4_7800, brightness: 100 };
    const OWN: Stored = Stored { enabled: 0, ..ACCENT };
    const RED: Look = Look { on: true, effect: Effect::Solid, color: 0x0000_00FF, brightness: 100, speed: 100, tinted: false };

    #[test]
    fn paths_name_the_settings() {
        assert_eq!(
            settings_of("\\\\?\\HID#VID_048D&PID_5711&MI_00#a&6420dd&0&0000#{4d1e55b2-f16f-11cf-88cb-001111000030}"),
            "Software\\Microsoft\\Lighting\\Devices\\HID#VID_048D&PID_5711&MI_00#a&6420dd&0&0000#{4d1e55b2-f16f-11cf-88cb-001111000030}"
        );
    }

    #[test]
    fn the_switch_is_written_last() {
        assert_eq!(changes(OWN, &RED), [("Color", 0xFF00_00FF), ("UseSystemAccentColor", 0), ("AmbientLightingEnabled", 1)]);
        let rainbow = Look { effect: Effect::Rainbow, brightness: 40, ..RED };
        assert_eq!(changes(OWN, &rainbow), [("EffectType", 2), ("EffectMode", 0), ("Brightness", 40), ("AmbientLightingEnabled", 1)]);
    }

    #[test]
    fn only_what_changes_is_written() {
        let red = Stored { enabled: 1, effect: 0, accent: 0, color: 0xFF00_00FF, brightness: 100 };
        assert!(changes(red, &RED).is_empty());
        assert_eq!(changes(red, &Look { brightness: 55, ..RED }), [("Brightness", 55)]);
        assert_eq!(changes(red, &Look { on: false, ..RED }), [("Brightness", 0)]);
        assert_eq!(changes(Stored { brightness: 0, ..red }, &RED), [("Brightness", 100)]);
        assert_eq!(changes(red, &Look { effect: Effect::Device, ..RED }), [("AmbientLightingEnabled", 0)]);
        assert!(changes(OWN, &Look::UNTOUCHED).is_empty());
    }

    /// Off and on, or another brightness, leaves the user's accent colour and moving effect alone.
    #[test]
    fn what_was_not_changed_stays() {
        let accent = look_of(ACCENT);
        assert_eq!(changes(ACCENT, &Look { on: false, ..accent }), [("Brightness", 0)]);
        assert_eq!(changes(Stored { brightness: 0, ..ACCENT }, &accent), [("Brightness", 100)]);
        assert_eq!(changes(ACCENT, &Look { color: 0x00FF_FFFF, ..accent }), [("Color", 0xFFFF_FFFF), ("UseSystemAccentColor", 0)]);
        let wave = Stored { effect: 4, ..ACCENT };
        assert_eq!(changes(wave, &Look { brightness: 30, ..look_of(wave) }), [("Brightness", 30)]);
        // Its own lighting, switched off here and on again: Windows' brightness comes back too.
        let off = Stored { enabled: 1, brightness: 0, ..OWN };
        assert_eq!(changes(off, &look_of(OWN)), [("AmbientLightingEnabled", 0), ("Brightness", 100)]);
    }

    #[test]
    fn reports_are_found_by_usage() {
        let list = [(0x01, 9), (0x02, 1), (0x20, 2), (0x22, 3), (0x50, 0x84), (0x60, 5), (0x70, 6)];
        let ids = Reports { attributes: 1, request: 2, response: 3, update: 0x84, control: 6 };
        assert_eq!((Reports::among(&list), Reports::among(&list[..5])), (Some(ids), None));
    }

    #[test]
    fn updates_name_their_lamps() {
        let colours: Vec<[u8; 4]> = (0..300u16).map(|i| [i as u8, 1, 2, 255]).collect();
        let one = updates(4, &colours[..1], &[0]);
        assert_eq!(
            (one.len(), one[0].len(), &one[0][..5], &one[0][19..27]),
            (1, 51, &[4, 1, 1, 0, 0][..], &[0, 1, 2, 255, 0, 0, 0, 0][..])
        );
        let changed: Vec<u16> = (290..300).collect();
        let two = updates(4, &colours, &changed);
        assert_eq!((two.len(), &two[0][..5], &two[1][..7]), (2, &[4, 8, 0, 0x22, 1][..], &[4, 2, 1, 0x2A, 1, 0x2B, 1][..]));
        assert_eq!(&two[1][19..27], [0x2A, 1, 2, 255, 0x2B, 1, 2, 255]);
        assert!(updates(4, &colours, &[]).is_empty());
    }

    #[test]
    fn colours_fit_the_lamps() {
        assert_eq!(Levels::FULL.fit([1, 128, 255]), [1, 128, 255, 255]);
        // What many home-made arrays declare: the intensity only on or off.
        let mut lamp = [0u8; 29];
        lamp[23..28].copy_from_slice(&[255, 255, 255, 1, 1]);
        assert_eq!(Levels::told(&lamp).fit([1, 128, 255]), [1, 128, 255, 1]);
        lamp[23..28].copy_from_slice(&[7, 3, 1, 10, 1]);
        assert_eq!(Levels::told(&lamp).fit([255, 128, 100]), [7, 2, 0, 10]);
        lamp[23..28].copy_from_slice(&[255, 0, 0, 100, 0]);
        assert_eq!(Levels::told(&lamp).fit([10, 0, 128]), [0, 0, 0, 50]);
    }

    #[test]
    fn stored_looks_are_read() {
        assert_eq!(look_of(OWN), Look { color: 0x00D4_7800, ..Look::UNTOUCHED });
        assert_eq!(look_of(Stored { accent: 0, color: 0xFF00_00FF, ..ACCENT }), RED);
        assert!(!look_of(Stored { brightness: 0, ..ACCENT }).on);
        assert_eq!(look_of(Stored { effect: 5, ..ACCENT }).effect, Effect::Rainbow);
    }
}
