//! Small helpers shared by drivers and the UI.
use std::time::{Duration, Instant};

use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW};
use windows::core::{HSTRING, PCWSTR};

use crate::device::DeviceKind;

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn from_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

pub fn hex4(v: u16) -> String {
    format!("{v:04X}")
}

pub fn clamp100(v: i32) -> i32 {
    v.clamp(0, 100)
}

/// Linear map lo..hi -> 0..100, clamped.
pub fn map_to_100(v: i32, lo: i32, hi: i32) -> i32 {
    if hi <= lo {
        return clamp100(v);
    }
    clamp100((v - lo) * 100 / (hi - lo))
}

/// Piecewise-linear interpolation through (mv[i], pct[i]); tables sorted by descending voltage.
pub fn interpolate(mv: i32, mv_table: &[i32], pct_table: &[i32]) -> i32 {
    if mv >= mv_table[0] {
        return pct_table[0];
    }
    for i in 1..mv_table.len() {
        if mv >= mv_table[i] {
            let span = (mv_table[i - 1] - mv_table[i]).max(1);
            return pct_table[i] + (pct_table[i - 1] - pct_table[i]) * (mv - mv_table[i]) / span;
        }
    }
    *pct_table.last().unwrap()
}

/// Device kind from its name, for devices whose driver or Bluetooth class does not say it.
/// Matching is per word: the name is lowercased and every run of non-letters becomes one space,
/// so " wf " is Sony's WF- line and " elite 8 " does not catch "Elite 85h". Order matters: the
/// precise kinds (mouse, keyboard, controller, microphone) come first, phones last.
pub fn guess_kind(name: &str) -> DeviceKind {
    let mut n = String::from(" ");
    for c in name.to_lowercase().chars() {
        if c.is_alphanumeric() {
            n.push(c);
        } else if !n.ends_with(' ') {
            n.push(' ');
        }
    }
    if !n.ends_with(' ') {
        n.push(' ');
    }
    let has = |s: &str| n.contains(s);
    let any = |list: &[&str]| list.iter().any(|s| n.contains(s));
    let worn = has("head") || has("earbud") || has("earphone");

    if any(MOUSE_NAMES) {
        return DeviceKind::Mouse;
    }
    if any(KEYBOARD_NAMES) {
        return DeviceKind::Keyboard;
    }
    if any(GAMEPAD_NAMES) && !worn {
        return DeviceKind::Gamepad;
    }
    if any(MICROPHONE_NAMES) && !worn {
        return DeviceKind::Microphone;
    }
    if any(SPEAKER_NAMES) && !worn && !has(" ear") {
        return DeviceKind::Speaker;
    }
    // In-ear: two buds. AirPods Max and other over-ear "… Max" are headsets.
    if any(EARBUDS_NAMES) && !has(" max") {
        return DeviceKind::Earbuds;
    }
    if any(HEADSET_NAMES) {
        return DeviceKind::Headset;
    }
    if any(PHONE_NAMES) {
        return DeviceKind::Phone;
    }
    DeviceKind::Other
}

// Name fragments per kind. A leading / trailing space means a word boundary there.
const MOUSE_NAMES: &[&str] = &[
    "mouse",
    "mice",
    "trackball",
    "claw",
    "trackpad",
    "touchpad",
    // Logitech
    " mx master",
    " mx anywhere",
    " mx vertical",
    " mx ergo",
    " lift ",
    " triathlon",
    " marathon",
    "superlight",
    " g pro wireless",
    " g502",
    " g305",
    " g304",
    " g309",
    " g703",
    " g705",
    " g903",
    " g603",
    " g604",
    " m185",
    " m190",
    " m325",
    " m330",
    " m337",
    " m350",
    " m510",
    " m535",
    " m585",
    " m590",
    " m650",
    " m705",
    " m720",
    " m750",
    // Razer, SteelSeries, Corsair, Roccat, HyperX, others
    "deathadder",
    " viper",
    "basilisk",
    " naga",
    "orochi",
    " pro click",
    " cobra",
    "lancehead",
    " mamba",
    "atheris",
    " rival ",
    "aerox",
    "harpoon",
    "dark core",
    " katar",
    "nightsword",
    "scimitar",
    " kone",
    "pulsefire",
    " model o",
    " model d",
    "lamzu",
    "finalmouse",
];
const KEYBOARD_NAMES: &[&str] = &[
    "keyboard",
    "keys",
    "klawiatura",
    "tastatur",
    "clavier",
    "teclado",
    "клавиатура",
    // Logitech
    " k380",
    " k400",
    " k480",
    " k580",
    " k585",
    " k650",
    " k780",
    " k810",
    " k860",
    " k950",
    " mx mechanical",
    " craft ",
    " g915",
    " g913",
    " g815",
    " g715",
    " g713",
    " g613",
    " g515",
    // Razer, Corsair, SteelSeries, HyperX, boards
    "blackwidow",
    "huntsman",
    "deathstalker",
    "ornata",
    " k100",
    " k70",
    " k65",
    " k63",
    " k57",
    " apex pro",
    " apex 7",
    " alloy",
    "keychron",
    "nuphy",
    " anne pro",
    "epomaker",
    "royal kludge",
    " rk61",
    " rk84",
    "lofree",
    " hhkb",
    " akko",
];
const GAMEPAD_NAMES: &[&str] = &[
    "controller",
    "gamepad",
    "joystick",
    " pad ",
    "xbox",
    "dualsense",
    "dualshock",
    "joy con",
    "joycon",
    "8bitdo",
    "stadia",
    "gamesir",
    "flydigi",
    " nacon",
    " scuf",
    "wolverine",
    " kishi",
    "raiju",
    "backbone",
    " legion go",
    "steam deck",
    "pro controller",
    "manette",
    "kontroler",
];
const MICROPHONE_NAMES: &[&str] = &[
    "microphone",
    "mikrofon",
    "микрофон",
    " mic ",
    " mic2",
    " mic 2",
    " mic mini",
    " lark",
    "hollyland",
    " rode ",
    "wireless go",
    " blink",
    " boya",
    "comica",
    "saramonic",
    "shure mv",
    " mv7",
    "deity",
    "sennheiser xs",
];
const SPEAKER_NAMES: &[&str] = &[
    "speaker",
    "głośnik",
    "lautsprecher",
    "enceinte",
    "altavoz",
    "колонка",
    "soundlink",
    "soundbar",
    "sound bar",
    " jbl flip",
    " jbl charge",
    " jbl go ",
    " jbl clip",
    " jbl xtreme",
    " jbl boombox",
    " jbl pulse",
    "partybox",
    " ue boom",
    "megaboom",
    "wonderboom",
    "hyperboom",
    "everboom",
    "epicboom",
    "soundcore motion",
    "soundcore flare",
    "soundcore boom",
    "soundcore select",
    " srs ",
    " ult field",
    "sonos roam",
    "sonos move",
    "beosound",
    "beolit",
    "emberton",
    "stanmore",
    "kilburn",
    "middleton",
    "stormbox",
    "echo dot",
    "homepod",
    "nest audio",
];
const EARBUDS_NAMES: &[&str] = &[
    "buds",
    "pods",
    "earbud",
    "earphone",
    " in ear",
    "true wireless",
    " tws",
    " wf ",
    " wf1000",
    " wi ",
    // Jabra Elite (the 45h / 85h are over-ear)
    " elite 3 ",
    " elite 4 ",
    " elite 5 ",
    " elite 7 ",
    " elite 8 ",
    " elite 10 ",
    " elite 65t",
    " elite 75t",
    " elite 85t",
    " elite active",
    // Sony, Beats, Bose, Sennheiser, Anker, JBL, Nothing, Shokz, others
    "liberty",
    " fit pro",
    "powerbeats",
    "beats flex",
    " ultra open",
    "momentum true",
    "momentum tw",
    " cx plus",
    " cx true",
    " tour pro",
    " live pro",
    " live free",
    " live beam",
    "vibe beam",
    "nothing ear",
    " cmf ",
    "soundpeats",
    " tozo",
    " qcy",
    "earfun",
    " go air",
    "raycon",
    "haylou",
    "freeclip",
    "openfit",
    " ath ck",
    " ath sq",
    " indy",
    " sesh",
    " minor ",
    " motif",
    " tune flex",
];
const HEADSET_NAMES: &[&str] = &[
    "head",
    "наушники",
    "słuchawki",
    "kopfhörer",
    "casque",
    "auriculares",
    " ear",
    " wh ",
    " audio",
    "pods",
    "buds",
    " ult wear",
    " studio3",
    " tune 5",
    " tune 6",
    " tune 7",
    " live 4",
    " live 5",
    " live 6",
    " live 7",
    // gaming
    "arctis",
    " cloud",
    " void",
    "virtuoso",
    "barracuda",
    "blackshark",
    "kraken",
    " nari",
    " hs80",
    " hs70",
    " hs65",
    " hs55",
    " hs35",
    " g435",
    " g535",
    " g733",
    " g933",
    " g935",
    " g pro x",
    "astro a",
    " a50",
    " stealth",
    "inzone",
    " rig 8",
    " rig 5",
    "maxwell",
    "audeze",
    // everyday
    "quietcomfort",
    " qc35",
    " qc45",
    " qc ultra",
    "momentum",
    "accentum",
    " pxc",
    " px7",
    " px8",
    "studio pro",
    " solo",
    " tour one",
    " life q",
    " space q",
    " space one",
    " major ",
    " monitor ii",
    "zone vibe",
    "zone wireless",
    "evolve",
    " engage",
    "blackwire",
    "voyager",
    "plantronics",
    "shokz",
    "openrun",
    " 85h",
    " 45h",
    " crusher",
    " hesh",
];
const PHONE_NAMES: &[&str] = &[
    "iphone",
    "smartphone",
    " phone",
    "телефон",
    " galaxy s",
    " galaxy z",
    " galaxy a",
    " galaxy note",
    " galaxy m",
    " pixel 6",
    " pixel 7",
    " pixel 8",
    " pixel 9",
    " pixel 10",
    "oneplus",
    " redmi",
    " poco ",
    "xiaomi",
    " moto ",
    "motorola",
    " huawei p",
    " huawei mate",
    " honor ",
    " nokia",
    " oppo",
    " vivo ",
    " xperia",
];

/// Simple deadline helper for polling loops.
pub struct Deadline(Instant);

impl Deadline {
    pub fn in_ms(ms: u64) -> Self {
        Self(Instant::now() + Duration::from_millis(ms))
    }
    pub fn left_ms(&self) -> u32 {
        self.0.saturating_duration_since(Instant::now()).as_millis() as u32
    }
    pub fn passed(&self) -> bool {
        Instant::now() >= self.0
    }
}

pub fn sleep_ms(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

/// Diagnostic line in `%TEMP%\bh2.log`, only when GearBar runs with the BH_DEBUG environment
/// variable set (the same file the taskbar program logs to).
/// BH_DEBUG is set (debug_log writes).
pub fn debug_on() -> bool {
    std::env::var_os("BH_DEBUG").is_some()
}

pub fn debug_log(msg: impl FnOnce() -> String) {
    if std::env::var_os("BH_DEBUG").is_some() {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(std::env::temp_dir().join("bh2.log")) {
            let _ = writeln!(f, "{}", msg());
        }
    }
}

/// FNV-1a over a string (used for keys that must stay stable but short).
pub fn fnv1a(s: &str) -> u32 {
    let mut h: u32 = 2166136261;
    for ch in s.encode_utf16() {
        h ^= ch as u32;
        h = h.wrapping_mul(16777619);
    }
    h
}

// ---- registry (HKCU) ---------------------------------------------------------------------------

pub fn reg_get_string(subkey: &str, value: &str) -> Option<String> {
    let (k, v) = (HSTRING::from(subkey), HSTRING::from(value));
    let mut size = 0u32;
    unsafe {
        // Any length: the settings are one string that grows with every renamed or hidden device.
        RegGetValueW(HKEY_CURRENT_USER, &k, &v, RRF_RT_REG_SZ, None, None, Some(&mut size)).ok().ok()?;
        let mut buf = vec![0u16; (size as usize).div_ceil(2)];
        RegGetValueW(HKEY_CURRENT_USER, &k, &v, RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr().cast()), Some(&mut size)).ok().ok()?;
        Some(from_wide(&buf))
    }
}

pub fn reg_get_dword(subkey: &str, value: &str) -> Option<u32> {
    let mut v: u32 = 0;
    let mut size = 4u32;
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(subkey),
            &HSTRING::from(value),
            windows::Win32::System::Registry::RRF_RT_REG_DWORD,
            None,
            Some(&mut v as *mut u32 as *mut core::ffi::c_void),
            Some(&mut size),
        )
    };
    r.is_ok().then_some(v)
}

pub fn reg_set_dword(subkey: &str, value: &str, data: u32) -> bool {
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(subkey),
            &HSTRING::from(value),
            windows::Win32::System::Registry::REG_DWORD.0,
            Some((&data as *const u32).cast()),
            4,
        )
        .is_ok()
    }
}

/// The motherboard's model, as its BIOS names it.
pub fn motherboard_name() -> Option<String> {
    let mut buf = [0u16; 128];
    let mut size = size_of_val(&buf) as u32;
    let found = unsafe {
        RegGetValueW(
            windows::Win32::System::Registry::HKEY_LOCAL_MACHINE,
            &HSTRING::from("HARDWARE\\DESCRIPTION\\System\\BIOS"),
            &HSTRING::from("BaseBoardProduct"),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    let name = found.is_ok().then(|| from_wide(&buf).trim().to_string())?;
    (!name.is_empty()).then_some(name)
}

pub fn reg_get_binary(subkey: &str, value: &str) -> Option<Vec<u8>> {
    let (k, v) = (HSTRING::from(subkey), HSTRING::from(value));
    let mut size = 0u32;
    unsafe {
        RegGetValueW(HKEY_CURRENT_USER, &k, &v, windows::Win32::System::Registry::RRF_RT_REG_BINARY, None, None, Some(&mut size))
            .ok()
            .ok()?;
        let mut buf = vec![0u8; size as usize];
        RegGetValueW(
            HKEY_CURRENT_USER,
            &k,
            &v,
            windows::Win32::System::Registry::RRF_RT_REG_BINARY,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
        .ok()
        .ok()?;
        buf.truncate(size as usize);
        Some(buf)
    }
}

pub fn reg_set_binary(subkey: &str, value: &str, data: &[u8]) -> bool {
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(subkey),
            &HSTRING::from(value),
            windows::Win32::System::Registry::REG_BINARY.0,
            Some(data.as_ptr().cast()),
            data.len() as u32,
        )
        .is_ok()
    }
}

pub fn reg_set_string(subkey: &str, value: &str, data: &str) -> bool {
    let w = wide(data);
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(subkey),
            &HSTRING::from(value),
            REG_SZ.0,
            Some(w.as_ptr().cast()),
            (w.len() * 2) as u32,
        )
        .is_ok()
    }
}

pub fn reg_delete_value(subkey: &str, value: &str) -> bool {
    unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(subkey), &HSTRING::from(value)).is_ok() }
}

pub fn pcwstr(w: &[u16]) -> PCWSTR {
    PCWSTR(w.as_ptr())
}

/// `%LOCALAPPDATA%\GearBar\<edition>`: data the program keeps (battery history). Separate from
/// the program folder, so it survives an update and the uninstaller asks before removing it.
pub fn data_dir(edition: &str) -> std::path::PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("GearBar").join(edition)
}

/// Moves `from` over `to` in one step (MoveFileEx, REPLACE_EXISTING | WRITE_THROUGH): `to` is
/// either the old or the new file, never a mix. Both must be on the same volume.
pub fn replace_file(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    use windows::Win32::Storage::FileSystem::{MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW};
    unsafe {
        MoveFileExW(&HSTRING::from(from.as_os_str()), &HSTRING::from(to.as_os_str()), MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)
    }
    .map_err(|e| std::io::Error::from_raw_os_error(e.code().0 & 0xFFFF))
}

/// Writes a whole file in one step (a temporary one beside it takes its place) and makes its folder
/// when that is missing: after an error the file is as before.
pub fn write_file(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(".tmp");
    let temporary = path.with_file_name(name);
    let written = std::fs::write(&temporary, bytes).and_then(|()| replace_file(&temporary, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    written
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Long settings must come back whole: read as missing, they would be replaced by defaults.
    #[test]
    fn long_registry_strings_round_trip() {
        let value = format!("Test-{}", std::process::id());
        let text = "настройки ".repeat(1_000);
        assert!(reg_set_string("Software\\GearBar", &value, &text));
        let read = reg_get_string("Software\\GearBar", &value);
        assert!(reg_delete_value("Software\\GearBar", &value));
        assert_eq!(read.as_deref(), Some(text.as_str()));
        assert_eq!(reg_get_string("Software\\GearBar", &value), None);
    }

    #[test]
    fn names_say_the_kind() {
        use crate::device::DeviceKind::*;
        let cases: &[(DeviceKind, &[&str])] = &[
            (
                Earbuds,
                &[
                    "WF-1000XM5",
                    "LinkBuds S",
                    "Galaxy Buds3 Pro",
                    "AirPods Pro",
                    "AirPods 4",
                    "Beats Fit Pro",
                    "Jabra Elite 8 Active",
                    "Jabra Elite 75t",
                    "Soundcore Liberty 4",
                    "Nothing Ear (2)",
                    "QCY T13 TWS",
                    "Bose QC Ultra Earbuds",
                    "Pixel Buds Pro",
                    "Razer Hammerhead True Wireless",
                    "EarFun Air Pro 3",
                    "Sony WI-C100",
                    "Marshall Minor III",
                    "JBL Tune Flex",
                    "Powerbeats Pro",
                ],
            ),
            (
                Headset,
                &[
                    "WH-1000XM5",
                    "AirPods Max",
                    "Jabra Elite 85h",
                    "Arctis Nova 7",
                    "HyperX Cloud Alpha Wireless",
                    "Razer BlackShark V2 Pro",
                    "Logitech G435",
                    "Corsair HS80 RGB Wireless",
                    "Xbox Wireless Headset",
                    "Bose QuietComfort 45",
                    "Sennheiser MOMENTUM 4",
                    "Beats Studio Pro",
                    "Marshall Major IV",
                    "JBL Tune 510BT",
                    "Bose SoundLink Around-Ear",
                    "Sony ULT WEAR",
                    "Беспроводные наушники",
                ],
            ),
            (
                Speaker,
                &[
                    "JBL Go 3",
                    "JBL Flip 6",
                    "JBL Charge 5",
                    "UE BOOM 3",
                    "WONDERBOOM 4",
                    "Bose SoundLink Flex",
                    "Sony SRS-XB13",
                    "Marshall Emberton II",
                    "Soundcore Motion 300",
                    "Portable Speaker",
                ],
            ),
            (
                Mouse,
                &[
                    "MX Master 3S",
                    "G502 X Plus",
                    "PRO X SUPERLIGHT",
                    "Razer DeathAdder V3 Pro",
                    "Razer Viper Ultimate",
                    "SteelSeries Rival 3 Wireless",
                    "Logitech M720 Triathlon",
                    "MX Anywhere 3S",
                    "Lift Vertical Ergonomic",
                ],
            ),
            (
                Keyboard,
                &[
                    "MX Keys S",
                    "K380 Multi-Device",
                    "Keychron K2",
                    "G915 TKL",
                    "Razer BlackWidow V4 Pro",
                    "Corsair K70 RGB PRO",
                    "NuPhy Air75",
                    "Magic Keyboard",
                ],
            ),
            (
                Gamepad,
                &[
                    "Xbox Wireless Controller",
                    "DualSense Wireless Controller",
                    "Pro Controller",
                    "8BitDo Ultimate",
                    "Joy-Con (L)",
                    "Razer Wolverine V2",
                ],
            ),
            (Microphone, &["Hollyland LARK A2", "DJI Mic 2", "RODE Wireless GO II", "Saramonic Blink500"]),
            (Phone, &["iPhone 15 Pro", "Galaxy S24 Ultra", "Pixel 8", "Nothing Phone (2)", "Redmi Note 13"]),
            (Other, &["Galaxy Watch6", "Unifying Receiver", "Surface Pen", ""]),
        ];
        for (kind, names) in cases {
            for name in *names {
                assert_eq!(guess_kind(name), *kind, "{name}");
            }
        }
    }
}
