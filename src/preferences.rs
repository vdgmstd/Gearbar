use std::collections::{BTreeMap, BTreeSet};

use gearbar::lighting::{Look, Looks};
use gearbar::util::{reg_delete_value, reg_get_string, reg_set_string};
use serde_json::{Map, Value, json};

const SETTINGS: &str = r"Software\GearBar";
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const PRODUCT: &str = "GearBar";
pub const LOW_BATTERY_CHOICES: [i32; 5] = [5, 10, 15, 20, 25];
/// How many of the devices online last stay on the taskbar, grey, while none is online (0: none,
/// the widget hides).
pub const KEEP_LAST_CHOICES: [u8; 4] = [0, 1, 2, 3];

/// Per-monitor strip placement on that display's taskbar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DisplayPlacement {
    Left,
    Right,
    /// Do not show the widget on this monitor.
    Off,
}

impl DisplayPlacement {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Right => "right",
            Self::Off => "off",
        }
    }

    pub fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "left" => Self::Left,
            "off" | "none" | "hidden" => Self::Off,
            _ => Self::Right,
        }
    }

    pub fn shows(self) -> bool {
        !matches!(self, Self::Off)
    }

    pub fn is_left(self) -> bool {
        matches!(self, Self::Left)
    }
}

pub struct Preferences {
    pub widget: bool,
    /// Legacy selection kept only while migrating; new code uses `placements`.
    pub displays: Option<BTreeSet<String>>,
    pub hidden: BTreeSet<String>,
    pub order: Vec<String>,
    /// Per-device display-name overrides (key → custom label). Empty / cleared → hardware name.
    pub names: BTreeMap<String, String>,
    /// Per-device icon picked by the user (key → `device_icons` id); it also sets the device's kind
    /// (its section in the list). Missing → what the driver found.
    pub icons: BTreeMap<String, String>,
    /// Warn once per discharge when percent is at or below this value (default 15).
    pub low_battery: i32,
    /// Start with Windows. Default on for new installs; persisted so Off stays Off.
    pub startup: bool,
    /// Light UI theme (flyout / chart / toasts). Default dark.
    pub light: bool,
    /// Taskbar widget look (strip::STYLE_*): battery, percent, or both.
    pub strip_style: u8,
    /// Keep asleep / disconnected (gray) devices on the taskbar strip. Default on (unchanged
    /// behaviour); turning it off leaves them in the flyout only.
    pub show_offline: bool,
    /// The flyout's "Disconnected devices" section is unfolded. Default folded.
    pub offline_open: bool,
    /// The flyout's "Lighting" section is unfolded.
    pub lights_open: bool,
    /// Devices whose options (sound, mouse...) are unfolded in the flyout. Default folded.
    pub expanded: BTreeSet<String>,
    /// With nothing online: how many of the devices online last stay on the taskbar (grey), so
    /// the widget does not vanish. One of KEEP_LAST_CHOICES; default 1.
    pub keep_last: u8,
    /// `"auto"` follows Windows. Any other value is a language code (`en`, `pl`, …).
    pub language: String,
    /// When `placements` is `None`, every connected display uses this (legacy “all monitors”).
    /// Only Left or Right — never Off.
    pub default_placement: DisplayPlacement,
    /// Per-monitor placement. `None` = all displays use `default_placement`.
    /// `Some(map)`: missing key → Off (new monitors stay hidden until chosen).
    pub placements: Option<BTreeMap<String, DisplayPlacement>>,
    /// "Fix Bluetooth sound quality": the microphone of a Bluetooth device that also plays sound
    /// is not allowed when it connects, so Windows never switches it to the low-quality
    /// hands-free mode. Default off.
    pub bt_sound_fix: bool,
    /// Bluetooth devices whose microphone the user allowed in the list: the fix leaves them be.
    pub mic_allowed: BTreeSet<String>,
    /// Microphones the fix turned off; allowed again when the fix is switched off.
    pub mic_blocked: BTreeSet<String>,
    /// The looks chosen for lights: most devices forget theirs without power.
    pub lights: Looks,
    /// Look for a new release by itself. Default on.
    pub update_check: bool,
    /// Install a new release by itself. Default on.
    pub update_install: bool,
    /// The release last installed by itself: when that did not work out, it is only announced, not
    /// tried again and again.
    pub update_tried: String,
}

impl Preferences {
    pub fn load(demo: bool) -> Self {
        let stored = if demo { None } else { reg_get_string(SETTINGS, "Preferences") };
        let json: Value = stored.and_then(|text| serde_json::from_str(&text).ok()).unwrap_or(Value::Null);
        let preferences = Self::from_json(&json);
        if !demo {
            crate::theme::set_light(preferences.light);
            crate::strip::set_style(preferences.strip_style);
            let _ = preferences.apply_startup();
            // Persist the default so later loads keep a stable On/Off choice.
            // Also rewrite when migrating off legacy displays/widget_side-only shapes.
            let needs_migration_save = json.get("startup").is_none()
                || (json.get("placements").is_none() && (json.get("displays").is_some() || json.get("widget_side").is_some()));
            if needs_migration_save {
                preferences.save();
            }
        }
        preferences
    }

    /// The settings in `json`; a missing or unusable value becomes its default.
    pub fn from_json(json: &Value) -> Self {
        let low = json["low_battery"].as_i64().unwrap_or(15) as i32;
        let hidden: BTreeSet<String> = json["hidden"].as_array().map(|items| strings(items)).unwrap_or_default();
        let order: Vec<String> =
            json["order"].as_array().map(|items| items.iter().filter_map(Value::as_str).map(str::to_owned).collect()).unwrap_or_default();
        let names: BTreeMap<String, String> = json["names"]
            .as_object()
            .map(|obj| obj.iter().filter_map(|(key, value)| value.as_str().map(|name| (key.clone(), name.to_owned()))).collect())
            .unwrap_or_default();
        // Collapse dual-path preference keys (e.g. Nova 4 cable PID → receiver identity).
        let hidden = hidden.into_iter().map(|key| crate::compatible::canonical_pref_key(&key)).collect();
        let names: BTreeMap<String, String> = names
            .into_iter()
            .map(|(key, name)| (crate::compatible::canonical_pref_key(&key), name))
            .filter(|(_, name)| !name.trim().is_empty())
            .collect();
        let icons: BTreeMap<String, String> = json["icons"]
            .as_object()
            .map(|obj| {
                obj.iter()
                    .filter_map(|(key, value)| {
                        let choice = gearbar::device_icons::choice_by_id(value.as_str()?)?;
                        Some((crate::compatible::canonical_pref_key(key), choice.id.to_owned()))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let mut seen = BTreeSet::new();
        let order: Vec<String> =
            order.into_iter().map(|key| crate::compatible::canonical_pref_key(&key)).filter(|key| seen.insert(key.clone())).collect();
        // Missing key → default On (and migrate older prefs that never stored this field).
        let startup = json["startup"].as_bool().unwrap_or(true);
        let light = json["light"].as_bool().unwrap_or(false);
        let strip_style = match json["strip_style"].as_str() {
            Some("percent") => crate::strip::STYLE_PERCENT,
            Some("both") => crate::strip::STYLE_BOTH,
            _ => crate::strip::STYLE_BATTERY,
        };
        let language = json["language"].as_str().map(str::trim).filter(|code| !code.is_empty()).unwrap_or("auto").to_string();
        let (default_placement, placements) = migrate_placements(json);
        Self {
            widget: json["widget"].as_bool().unwrap_or(true),
            displays: json["displays"].as_array().map(|items| strings(items)),
            hidden,
            order,
            names,
            icons,
            low_battery: if LOW_BATTERY_CHOICES.contains(&low) { low } else { 15 },
            startup,
            light,
            strip_style,
            show_offline: json["show_offline"].as_bool().unwrap_or(true),
            offline_open: json["offline_open"].as_bool().unwrap_or(false),
            lights_open: json["lights_open"].as_bool().unwrap_or(true),
            expanded: json["expanded"].as_array().map(|items| strings(items)).unwrap_or_default(),
            keep_last: json["keep_last"].as_u64().map(|n| n as u8).filter(|n| KEEP_LAST_CHOICES.contains(n)).unwrap_or(1),
            language,
            default_placement,
            placements,
            bt_sound_fix: json["bt_sound_fix"].as_bool().unwrap_or(false),
            mic_allowed: json["mic_allowed"].as_array().map(|items| strings(items)).unwrap_or_default(),
            mic_blocked: json["mic_blocked"].as_array().map(|items| strings(items)).unwrap_or_default(),
            lights: json["lights"]
                .as_object()
                .map(|obj| obj.iter().filter_map(|(key, look)| Some((key.clone(), Look::from_json(look)?))).collect())
                .unwrap_or_default(),
            update_check: json["update_check"].as_bool().unwrap_or(true),
            update_install: json["update_install"].as_bool().unwrap_or(true),
            update_tried: json["update_tried"].as_str().unwrap_or_default().to_owned(),
        }
    }

    pub fn to_json(&self) -> Value {
        json!({
            "widget": self.widget,
            "hidden": self.hidden,
            "order": self.order,
            "names": self.names,
            "icons": self.icons,
            "low_battery": self.low_battery,
            "startup": self.startup,
            "light": self.light,
            "strip_style": match self.strip_style {
                crate::strip::STYLE_PERCENT => "percent",
                crate::strip::STYLE_BOTH => "both",
                _ => "battery",
            },
            "show_offline": self.show_offline,
            "offline_open": self.offline_open,
            "lights_open": self.lights_open,
            "expanded": self.expanded,
            "keep_last": self.keep_last,
            "language": self.language,
            "default_side": self.default_placement.as_str(),
            "placements": self.placements.as_ref().map(|map| map.iter().map(|(id, place)| (id.clone(), place.as_str())).collect::<BTreeMap<_, _>>()),
            "bt_sound_fix": self.bt_sound_fix,
            "mic_allowed": self.mic_allowed,
            "mic_blocked": self.mic_blocked,
            "lights": self.lights.iter().map(|(key, look)| (key.clone(), look.to_json())).collect::<Map<_, _>>(),
            "update_check": self.update_check,
            "update_install": self.update_install,
            "update_tried": self.update_tried,
        })
    }

    /// False when Windows did not take them.
    pub fn save(&self) -> bool {
        reg_set_string(SETTINGS, "Preferences", &self.to_json().to_string())
    }

    /// These settings with those of a backup in their place. What the backup does not mention stays
    /// as it is (among the lights: each light), and what this version does not know is ignored.
    /// None when a value is of the wrong kind.
    pub fn restored(&self, backup: &Value) -> Option<Self> {
        let backup = backup.as_object()?;
        let mut json = self.to_json();
        for (key, current) in json.as_object_mut()? {
            let Some(value) = backup.get(key) else { continue };
            if !fits(key, current, value) {
                return None;
            }
            match (key.as_str(), value) {
                ("lights", Value::Object(looks)) => current.as_object_mut()?.extend(looks.clone()),
                _ => *current = value.clone(),
            }
        }
        let mut restored = Self::from_json(&json);
        // A number or a word that is none of the choices was read as the default.
        let read = restored.to_json();
        let single = |value: &Value| !matches!(value, Value::Array(_) | Value::Object(_) | Value::Null);
        if json.as_object()?.iter().any(|(key, value)| single(value) && read[key] != *value) {
            return None;
        }
        restored.update_tried = self.update_tried.clone();
        Some(restored)
    }

    /// A backup from a PC with other monitors can leave the widget on none of those `connected`:
    /// then these get the default place.
    pub fn show_somewhere(&mut self, connected: &BTreeSet<String>) {
        let Some(map) = &mut self.placements else { return };
        let shown = |id: &String| map.get(id).is_some_and(|place| place.shows());
        if map.values().any(|place| place.shows()) && !connected.iter().any(shown) {
            map.retain(|id, _| !connected.contains(id));
        }
    }

    pub fn toggle_startup(&mut self) -> bool {
        self.startup = !self.startup;
        self.apply_startup()
    }

    /// Has Windows start GearBar, or not, as chosen.
    pub fn apply_startup(&self) -> bool {
        apply_startup(self.startup)
    }

    /// Flip light/dark UI theme and apply it immediately. Caller persists with `save()`.
    pub fn toggle_light(&mut self) {
        self.light = !self.light;
        crate::theme::set_light(self.light);
    }

    /// Effective placement for a monitor device id (`\\.\DISPLAYn`).
    #[cfg(test)]
    pub fn placement_for(&self, display: &str) -> DisplayPlacement {
        match &self.placements {
            None => self.default_placement,
            Some(map) => map.get(display).copied().unwrap_or(DisplayPlacement::Off),
        }
    }

    /// Placement on `display` given the displays connected now. A display without its own entry
    /// stays Off while another connected display shows the widget; when none does (Windows gave
    /// the screen a new name: remote / virtual displays, docking), it gets the default placement
    /// so the widget never disappears everywhere.
    pub fn placement_among(&self, display: &str, connected: &BTreeSet<String>) -> DisplayPlacement {
        let Some(map) = &self.placements else { return self.default_placement };
        if let Some(place) = map.get(display) {
            return *place;
        }
        let shown_elsewhere = connected.iter().any(|id| map.get(id).is_some_and(|place| place.shows()));
        if shown_elsewhere { DisplayPlacement::Off } else { self.default_placement }
    }

    #[cfg(test)]
    pub fn shows_on(&self, display: &str) -> bool {
        self.widget && self.placement_for(display).shows()
    }

    /// Set one monitor's Left / Right / Off. Materializes the per-display map from
    /// “all monitors” mode using `known` connected (+ remembered) display ids.
    pub fn set_placement(&mut self, display: &str, place: DisplayPlacement, known: &[String]) {
        let mut map = match self.placements.take() {
            Some(existing) => existing,
            None => {
                let mut fresh = BTreeMap::new();
                for id in known {
                    fresh.insert(id.clone(), self.default_placement);
                }
                fresh
            }
        };
        map.insert(display.to_owned(), place);
        self.placements = Some(map);
        // Drop legacy field so saves stay on the new model.
        self.displays = None;
    }

    /// Set how many devices stay on the taskbar while none is online; ignores other values.
    pub fn set_keep_last(&mut self, value: u8) {
        if KEEP_LAST_CHOICES.contains(&value) {
            self.keep_last = value;
        }
    }

    /// Set the low-battery warning level; ignores values outside LOW_BATTERY_CHOICES.
    pub fn set_low_battery(&mut self, value: i32) {
        if LOW_BATTERY_CHOICES.contains(&value) {
            self.low_battery = value;
        }
    }

    pub fn cycle_low_battery(&mut self) {
        let index = LOW_BATTERY_CHOICES.iter().position(|v| *v == self.low_battery).unwrap_or(2);
        self.low_battery = LOW_BATTERY_CHOICES[(index + 1) % LOW_BATTERY_CHOICES.len()];
    }

    /// Whether this device is drawn on the taskbar strip (Photoshop-style layer eye).
    /// PC battery uses an opt-in key so it stays hidden until the user shows it.
    pub fn strip_visible(&self, key: &str) -> bool {
        if key == "system:battery" { self.hidden.contains("system:battery-opt-in") } else { !self.hidden.contains(key) }
    }

    pub fn toggle_strip_visible(&mut self, key: &str) {
        let flag = if key == "system:battery" { "system:battery-opt-in" } else { key };
        if !self.hidden.remove(flag) {
            self.hidden.insert(flag.to_owned());
        }
    }

    /// Custom display name when set; otherwise `hardware` unchanged.
    pub fn display_name(&self, key: &str, hardware: &str) -> String {
        self.names.get(key).cloned().unwrap_or_else(|| hardware.to_owned())
    }

    /// Save a trimmed non-empty override; empty/whitespace clears back to the hardware name.
    pub fn set_custom_name(&mut self, key: &str, name: &str) {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            self.names.remove(key);
        } else {
            self.names.insert(key.to_owned(), trimmed.to_owned());
        }
    }

    /// The user's icon for a device (a `device_icons` id), or `None` to go back to the detected one.
    pub fn set_custom_icon(&mut self, key: &str, icon: Option<&str>) {
        match icon.and_then(gearbar::device_icons::choice_by_id) {
            Some(choice) => {
                self.icons.insert(key.to_owned(), choice.id.to_owned());
            }
            None => {
                self.icons.remove(key);
            }
        }
    }

    /// Apply the user's names and kinds onto the device list (strip / flyout / chart).
    pub fn apply_overrides(&self, devices: &mut [gearbar::device::DeviceStatus]) {
        for device in devices {
            if let Some(name) = self.names.get(&device.key) {
                device.name = name.clone();
            }
            if let Some(choice) = self.icons.get(&device.key).and_then(|id| gearbar::device_icons::choice_by_id(id)) {
                device.kind = choice.kind;
                device.icon = Some(choice.icon);
            }
        }
    }
}

/// Load new `placements` / `default_side`, or migrate legacy `displays` + `widget_side`.
fn migrate_placements(json: &Value) -> (DisplayPlacement, Option<BTreeMap<String, DisplayPlacement>>) {
    let legacy_side = match json["widget_side"].as_str().or_else(|| json["default_side"].as_str()) {
        Some("left") => DisplayPlacement::Left,
        _ => DisplayPlacement::Right,
    };
    if let Some(obj) = json["placements"].as_object() {
        let mut map = BTreeMap::new();
        for (id, value) in obj {
            if let Some(text) = value.as_str() {
                map.insert(id.clone(), DisplayPlacement::parse(text));
            }
        }
        // Explicit empty object still means “customized, everything Off until set”.
        return (legacy_side.max_side(), Some(map));
    }
    // Legacy: displays null → all monitors at widget_side / Right.
    match &json["displays"] {
        Value::Null => (legacy_side.max_side(), None),
        Value::Array(items) => {
            let selected = strings(items);
            let mut map = BTreeMap::new();
            for id in selected {
                map.insert(id, legacy_side.max_side());
            }
            // Empty selection → all Off (materialized empty map).
            (legacy_side.max_side(), Some(map))
        }
        _ => (DisplayPlacement::Right, None),
    }
}

impl DisplayPlacement {
    /// Default / all-monitors side is never Off.
    fn max_side(self) -> Self {
        match self {
            Self::Left => Self::Left,
            Self::Right | Self::Off => Self::Right,
        }
    }
}

/// Whether a backup's `value` is of the same kind as the setting `current` that it replaces.
fn fits(key: &str, current: &Value, value: &Value) -> bool {
    match (key, current, value) {
        ("lights", _, Value::Object(looks)) => looks.values().all(|look| Look::from_json(look).is_some()),
        ("placements", _, Value::Null) => true,
        ("placements", _, Value::Object(places)) => {
            places.values().all(|place| place.as_str().is_some_and(|place| DisplayPlacement::parse(place).as_str() == place))
        }
        (_, Value::Bool(_), Value::Bool(_)) | (_, Value::Number(_), Value::Number(_)) | (_, Value::String(_), Value::String(_)) => true,
        (_, Value::Array(_), Value::Array(items)) => items.iter().all(Value::is_string),
        (_, Value::Object(_), Value::Object(map)) => map.values().all(Value::is_string),
        _ => false,
    }
}

fn strings(items: &[Value]) -> BTreeSet<String> {
    items.iter().filter_map(Value::as_str).map(str::to_owned).collect()
}

pub fn startup_enabled() -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    reg_get_string(RUN, PRODUCT).is_some_and(|command| command.eq_ignore_ascii_case(&format!("\"{}\"", exe.display())))
}

fn apply_startup(want: bool) -> bool {
    if want == startup_enabled() {
        return true;
    }
    if !want {
        return reg_delete_value(RUN, PRODUCT);
    }
    let Ok(exe) = std::env::current_exe() else { return false };
    reg_set_string(RUN, PRODUCT, &format!("\"{}\"", exe.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_display_shows_when_no_connected_display_does() {
        let mut preferences = Preferences::load(true);
        preferences.set_placement("1", DisplayPlacement::Right, &["1".to_string()]);
        let only_new: BTreeSet<String> = ["10".to_string()].into();
        assert_eq!(preferences.placement_among("10", &only_new), preferences.default_placement);
        let both: BTreeSet<String> = ["1".to_string(), "10".to_string()].into();
        assert_eq!(preferences.placement_among("10", &both), DisplayPlacement::Off);
        assert_eq!(preferences.placement_among("1", &both), DisplayPlacement::Right);
    }

    #[test]
    fn all_monitors_default_right() {
        let preferences = Preferences::load(true);
        assert!(preferences.shows_on("1") && preferences.shows_on("2"));
        assert_eq!(preferences.placement_for("1"), DisplayPlacement::Right);
        assert!(preferences.placements.is_none());
    }

    #[test]
    fn set_placement_materializes_all_known() {
        let mut preferences = Preferences::load(true);
        preferences.default_placement = DisplayPlacement::Right;
        preferences.set_placement("1", DisplayPlacement::Left, &["1".into(), "2".into()]);
        assert_eq!(preferences.placement_for("1"), DisplayPlacement::Left);
        assert_eq!(preferences.placement_for("2"), DisplayPlacement::Right);
        assert_eq!(preferences.placement_for("3"), DisplayPlacement::Off);
        preferences.set_placement("2", DisplayPlacement::Off, &["1".into(), "2".into()]);
        assert!(!preferences.shows_on("2"));
        assert!(preferences.shows_on("1"));
    }

    #[test]
    fn migrate_legacy_display_selection() {
        let json = json!({
            "widget": true,
            "displays": ["\\\\.\\DISPLAY2"],
            "widget_side": "left"
        });
        let (default, placements) = migrate_placements(&json);
        assert_eq!(default, DisplayPlacement::Left);
        let map = placements.expect("materialized");
        assert_eq!(map.get(r"\\.\DISPLAY2"), Some(&DisplayPlacement::Left));
        assert!(!map.contains_key(r"\\.\DISPLAY1"));
    }

    #[test]
    fn settings_round_trip() {
        let mut preferences = Preferences::load(true);
        let defaults = preferences.to_json();
        assert_eq!(Preferences::from_json(&defaults).to_json(), defaults);
        preferences.set_placement("1", DisplayPlacement::Left, &["1".into(), "2".into()]);
        preferences.set_custom_name("mouse:1", "Desk mouse");
        preferences.set_custom_icon("mouse:1", Some("xbox"));
        preferences.strip_style = crate::strip::STYLE_BOTH;
        preferences.lights.insert("light:1".into(), Look::UNTOUCHED);
        preferences.update_tried = "1.5.0".into();
        let json = preferences.to_json();
        assert_ne!(json, defaults);
        assert_eq!(Preferences::from_json(&json).to_json(), json);
    }

    #[test]
    fn a_backup_changes_only_what_it_mentions() {
        let mut now = Preferences::load(true);
        now.low_battery = 25;
        now.update_tried = "1.5.0".into();
        now.set_custom_name("mouse:1", "Mine");
        now.lights.insert("light:here".into(), Look::UNTOUCHED);
        now.lights.insert("light:both".into(), Look::UNTOUCHED);
        let off = Look { on: false, ..Look::UNTOUCHED };
        let backup = json!({
            "names": { "mouse:2": "Other" },
            "lights": { "light:both": off.to_json() },
            "update_tried": "9.9.9",
            "displays": ["1"],
            "from_the_future": 5,
        });
        let restored = now.restored(&backup).unwrap();
        assert_eq!((restored.low_battery, restored.update_tried.as_str()), (25, "1.5.0"));
        assert_eq!(restored.names, BTreeMap::from([("mouse:2".to_string(), "Other".to_string())]));
        assert_eq!(restored.lights, Looks::from([("light:here".into(), Look::UNTOUCHED), ("light:both".into(), off)]));
        assert!(restored.placements.is_none());
    }

    #[test]
    fn a_backup_with_wrong_values_is_refused() {
        let now = Preferences::load(true);
        for wrong in [
            json!([]),
            json!({ "widget": 1 }),
            json!({ "low_battery": "15" }),
            json!({ "low_battery": 16 }),
            json!({ "keep_last": 257 }),
            json!({ "strip_style": "huge" }),
            json!({ "order": ["a", 1] }),
            json!({ "names": { "a": null } }),
            json!({ "placements": { "1": "middle" } }),
            json!({ "placements": [] }),
            json!({ "lights": { "a": { "on": true } } }),
        ] {
            assert!(now.restored(&wrong).is_none(), "{wrong}");
        }
    }

    #[test]
    fn a_backup_from_other_monitors_hides_nothing() {
        let connected: BTreeSet<String> = ["1".to_string()].into();
        let mut preferences = Preferences::load(true);
        let place = |preferences: &mut Preferences, first, second| {
            preferences.placements = Some(BTreeMap::from([("1".to_string(), first), ("2".to_string(), second)]));
            preferences.show_somewhere(&connected);
            preferences.placement_among("1", &connected)
        };
        assert_eq!(place(&mut preferences, DisplayPlacement::Off, DisplayPlacement::Left), DisplayPlacement::Right);
        assert_eq!(place(&mut preferences, DisplayPlacement::Off, DisplayPlacement::Off), DisplayPlacement::Off);
        assert_eq!(place(&mut preferences, DisplayPlacement::Left, DisplayPlacement::Off), DisplayPlacement::Left);
    }

    #[test]
    fn language_defaults_to_auto() {
        let preferences = Preferences::load(true);
        assert_eq!(preferences.language, "auto");
    }

    #[test]
    fn keeps_zero_to_three_last_devices() {
        let mut preferences = Preferences::load(true);
        assert_eq!(preferences.keep_last, 1);
        preferences.set_keep_last(0);
        assert_eq!(preferences.keep_last, 0);
        preferences.set_keep_last(7);
        assert_eq!(preferences.keep_last, 0);
        preferences.set_keep_last(3);
        assert_eq!(preferences.keep_last, 3);
    }

    #[test]
    fn cycles_low_battery_thresholds() {
        let mut preferences = Preferences::load(true);
        assert_eq!(preferences.low_battery, 15);
        preferences.cycle_low_battery();
        assert_eq!(preferences.low_battery, 20);
    }

    #[test]
    fn strip_visibility_eye_toggles() {
        let mut preferences = Preferences::load(true);
        assert!(preferences.strip_visible("mouse:1"));
        preferences.toggle_strip_visible("mouse:1");
        assert!(!preferences.strip_visible("mouse:1"));
        preferences.toggle_strip_visible("mouse:1");
        assert!(preferences.strip_visible("mouse:1"));

        assert!(!preferences.strip_visible("system:battery"));
        preferences.toggle_strip_visible("system:battery");
        assert!(preferences.strip_visible("system:battery"));
        preferences.toggle_strip_visible("system:battery");
        assert!(!preferences.strip_visible("system:battery"));
    }

    #[test]
    fn custom_names_set_and_clear() {
        let mut preferences = Preferences::load(true);
        assert_eq!(preferences.display_name("mouse:1", "Hardware"), "Hardware");
        preferences.set_custom_name("mouse:1", "  Desk mouse  ");
        assert_eq!(preferences.display_name("mouse:1", "Hardware"), "Desk mouse");
        preferences.set_custom_name("mouse:1", "   ");
        assert_eq!(preferences.display_name("mouse:1", "Hardware"), "Hardware");
        assert!(!preferences.names.contains_key("mouse:1"));
    }

    #[test]
    fn custom_icon_sets_kind_and_resets() {
        use gearbar::device::{DeviceKind, DeviceStatus};
        use gearbar::icons::Icon;
        let mut preferences = Preferences::load(true);
        let mut devices = vec![DeviceStatus { key: "bt:1".into(), kind: DeviceKind::Headset, ..Default::default() }];
        preferences.set_custom_icon("bt:1", Some("xbox"));
        preferences.apply_overrides(&mut devices);
        assert_eq!((devices[0].kind, devices[0].icon()), (DeviceKind::Gamepad, Icon::Xbox));
        preferences.set_custom_icon("bt:1", Some("no-such-icon"));
        assert!(preferences.icons.is_empty());
    }
}
