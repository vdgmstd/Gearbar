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
//! Checked on a Gigabyte B850M EAGLE WIFI7 (048D:5711).
use super::{Driver, Effect, Kind, Look, Shown, Target, key_of};
use crate::device::DeviceKind;
use crate::drivers::razer::clean_name;
use crate::hid::{self, HidColl};
use crate::util::{guess_kind, motherboard_name, reg_get_dword, reg_set_dword};

pub(super) const DRIVER: Driver = Driver { find, show, holds: |_| true, again: None, blind: |_| false, dims: |_| false };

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
            let kind = match guess_kind(&name) {
                // "RGB Controller" is a hub, not a gamepad.
                DeviceKind::Other | DeviceKind::Gamepad => Kind::Case,
                known => Kind::Device(known),
            };
            Some(Target {
                key: key_of(c.vid, &name),
                name,
                kind,
                effects: vec![Effect::Solid, Effect::Breathing, Effect::Rainbow, Effect::Device],
                coll: c.clone(),
                data: Vec::new(),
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A device Windows drives with the accent colour, and one left to itself.
    const ACCENT: Stored = Stored { enabled: 1, effect: 0, accent: 1, color: 0xFFD4_7800, brightness: 100 };
    const OWN: Stored = Stored { enabled: 0, ..ACCENT };
    const RED: Look = Look { on: true, effect: Effect::Solid, color: 0x0000_00FF, brightness: 100 };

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
    fn stored_looks_are_read() {
        assert_eq!(look_of(OWN), Look { color: 0x00D4_7800, ..Look::UNTOUCHED });
        assert_eq!(look_of(Stored { accent: 0, color: 0xFF00_00FF, ..ACCENT }), RED);
        assert!(!look_of(Stored { brightness: 0, ..ACCENT }).on);
        assert_eq!(look_of(Stored { effect: 5, ..ACCENT }).effect, Effect::Rainbow);
    }
}
