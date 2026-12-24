//! Backup: one JSON file with everything GearBar keeps, saved by the user, and by GearBar itself
//! before a restore and before an update.
//!
//! In it: the settings (`preferences`), the devices set up by hand, the last readings, the list of
//! ignored devices, the battery history, the user's language files and Windows' pointer settings.
//! Left out is what only matters for a moment (`update_tried`).
//!
//! A restore checks the whole file first and refuses it for any value of the wrong kind. Unknown
//! values are ignored. Something missing from the file stays as it is now. The battery history is a
//! log, not a setting: the points of the file are added to those already there. Language files that
//! the backup does not have are left alone, and so is the battery of this very PC: that of the
//! backup may be another one.
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};

use gearbar::i18n::tr;
use gearbar::pointer::{self, PointerState};
use gearbar::util::write_file;
use serde_json::{Map, Value, json};
use windows::Win32::Foundation::{ERROR_CANCELLED, HWND, SYSTEMTIME};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::Shell::IFileDialog;
use windows::core::{HRESULT, HSTRING, w};

use crate::history::{self, Point};
use crate::preferences::Preferences;
use crate::remembered;
use crate::setup::{self, DeviceProfile};
use crate::{support, updater};

const FORMAT: &str = "gearbar-backup";
/// Raised only when older versions would misread the file; new values alone do not need it.
const VERSION: u64 = 1;
/// Far more than years of use make; anything bigger is not a backup.
const MAX_BYTES: usize = 32 * 1024 * 1024;
/// Automatic copies, in GearBar's folder.
const AUTOMATIC: &str = "backups";
/// The names of automatic copies, `d` for a digit: only such files are ever removed.
const AUTOMATIC_NAME: &str = "GearBar-automatic-dddd-dd-dd-dddddd-ddd.json";
/// How many automatic copies stay.
const KEPT: usize = 5;
const LANGUAGES: &str = "Languages";

/// Why a backup was not written or not taken.
#[derive(Debug, PartialEq, Eq)]
pub enum Problem {
    Foreign,
    Newer,
    Damaged,
    TooLarge,
    /// Windows' own words.
    Io(String),
}

impl Problem {
    pub fn text(&self) -> String {
        match self {
            Self::Foreign => tr("This file is not a GearBar copy."),
            Self::Newer => tr("This copy was made by a newer version of GearBar. Update GearBar first."),
            Self::Damaged => tr("This copy is damaged."),
            Self::TooLarge => tr("The file is too large."),
            Self::Io(text) => text.clone(),
        }
    }
}

impl From<std::io::Error> for Problem {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error.to_string())
    }
}

/// What is kept outside GearBar's folder.
pub struct Settings {
    pub preferences: Value,
    pub ignored: String,
    pub pointer: PointerState,
}

impl Settings {
    /// With `preferences` as the running program has them.
    pub fn now(preferences: Value) -> Self {
        Self { preferences, ignored: gearbar::device::ignore_list(), pointer: pointer::read() }
    }
}

/// A checked backup. None: the file says nothing about it.
#[derive(Debug)]
pub struct Backup {
    created: String,
    pub preferences: Value,
    pub ignored: Option<String>,
    pub pointer: Option<PointerState>,
    pub remembered: Option<Vec<Value>>,
    profiles: Option<Vec<DeviceProfile>>,
    history: BTreeMap<String, Vec<Point>>,
    languages: BTreeMap<String, String>,
}

/// `%LOCALAPPDATA%\GearBar`.
pub fn folder() -> Result<PathBuf, Problem> {
    let base = std::env::var_os("LOCALAPPDATA").ok_or(Problem::Io("LOCALAPPDATA".into()))?;
    Ok(PathBuf::from(base).join("GearBar"))
}

// ---- writing -----------------------------------------------------------------------------------

fn now() -> SYSTEMTIME {
    unsafe { GetLocalTime() }
}

/// The name offered for a copy saved by the user.
pub fn suggested_name() -> String {
    let t = now();
    format!("GearBar-backup-{:04}-{:02}-{:02}.json", t.wYear, t.wMonth, t.wDay)
}

/// The files of a folder with `extension`, as (name without it, path).
fn files(folder: &Path, extension: &str) -> Vec<(String, PathBuf)> {
    let paths = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.path());
    paths
        .filter(|path| path.extension().is_some_and(|found| found.eq_ignore_ascii_case(extension)) && path.is_file())
        .filter_map(|path| Some((path.file_stem()?.to_str()?.to_owned(), path)))
        .collect()
}

/// An error when a file is there but cannot be read: GearBar's readers take that for "nothing", and
/// the copy would lack it without a word.
fn readable(path: &Path) -> std::io::Result<&Path> {
    match std::fs::File::open(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
        _ => Ok(path),
    }
}

/// The backup of the current state as a file's contents.
fn content(folder: &Path, settings: &Settings) -> Result<Vec<u8>, Problem> {
    let mut preferences = settings.preferences.clone();
    if let Some(preferences) = preferences.as_object_mut() {
        preferences.remove("update_tried");
    }
    let (devices, online) = remembered::load_file(readable(&folder.join(remembered::FILE))?);
    let profiles = setup::load_file(readable(&folder.join(setup::FILE))?);
    let mut history = Map::new();
    for (name, path) in files(&folder.join(history::FOLDER), "json") {
        if is_history_name(&name) {
            history.insert(name, history::to_json(&history::load_file(readable(&path)?)));
        }
    }
    let mut languages = Map::new();
    for (stem, path) in files(&folder.join(LANGUAGES), "txt") {
        let name = format!("{stem}.txt");
        if is_language_name(&name) {
            languages.insert(name, String::from_utf8_lossy(&std::fs::read(path)?).into());
        }
    }
    let t = now();
    let backup = json!({
        "format": FORMAT,
        "version": VERSION,
        "app": env!("CARGO_PKG_VERSION"),
        "created": format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond),
        "preferences": preferences,
        "devices": {
            "remembered": remembered::encode(&devices, &online),
            "profiles": profiles.iter().filter(|profile| profile.is_sound()).map(DeviceProfile::to_json).collect::<Value>(),
            "ignored": settings.ignored,
        },
        "history": history,
        "languages": languages,
        "pointer": { "speed": settings.pointer.speed, "precision": settings.pointer.precision },
    });
    let bytes = backup.to_string().into_bytes();
    // A copy that could not be restored would only seem to be one.
    parse(&bytes)?;
    Ok(bytes)
}

/// Saves the current state as `path`.
pub fn save(path: &Path, settings: &Settings) -> Result<(), Problem> {
    Ok(write_file(path, &content(&folder()?, settings)?)?)
}

/// Saves the current state among the automatic copies in `folder`.
pub fn save_automatic(folder: &Path, settings: &Settings) -> Result<PathBuf, Problem> {
    let t = now();
    let (date, time) = ((t.wYear, t.wMonth, t.wDay), (t.wHour, t.wMinute, t.wSecond, t.wMilliseconds));
    let name =
        format!("GearBar-automatic-{:04}-{:02}-{:02}-{:02}{:02}{:02}-{:03}.json", date.0, date.1, date.2, time.0, time.1, time.2, time.3);
    let path = folder.join(AUTOMATIC).join(name);
    write_file(&path, &content(folder, settings)?)?;
    Ok(path)
}

/// Removes the oldest automatic copies, never `newest`, which a clock set back can make look old.
pub fn remove_old(folder: &Path, newest: &Path) {
    let mut old: Vec<PathBuf> = files(&folder.join(AUTOMATIC), "json").into_iter().map(|(_, path)| path).collect();
    old.retain(|path| path != newest && is_automatic(path));
    old.sort();
    for path in old.iter().rev().skip(KEPT - 1) {
        let _ = std::fs::remove_file(path);
    }
}

/// The automatic copy before an update. The update goes on without it.
pub fn before_update(preferences: Value) {
    if let Ok(folder) = folder()
        && let Ok(copy) = save_automatic(&folder, &Settings::now(preferences))
    {
        remove_old(&folder, &copy);
    }
}

// ---- names -------------------------------------------------------------------------------------

/// Whether `text` looks like `shape`, where `d` stands for a digit.
fn has_shape(text: &str, shape: &str) -> bool {
    text.len() == shape.len() && text.bytes().zip(shape.bytes()).all(|(c, s)| if s == b'd' { c.is_ascii_digit() } else { c == s })
}

fn is_automatic(path: &Path) -> bool {
    path.file_name().and_then(|name| name.to_str()).is_some_and(|name| has_shape(name, AUTOMATIC_NAME))
}

/// Whether `name` is a plain file name: nothing that leads to another folder, to a stream inside a
/// file or to one of Windows' devices ("CON", "com1.txt").
fn is_plain_name(name: &str) -> bool {
    let device = name.split('.').next().unwrap_or_default().trim_end().to_uppercase();
    let port = device.strip_prefix("COM").or_else(|| device.strip_prefix("LPT"));
    let reserved = matches!(device.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
        || port.is_some_and(|n| matches!(n, "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "\u{b9}" | "\u{b2}" | "\u{b3}"));
    let allowed = |c: char| !c.is_control() && !r#"\/:*?"<>|"#.contains(c);
    !reserved
        && !name.starts_with('.')
        && !name.ends_with(['.', ' '])
        && (1..=200).contains(&name.chars().count())
        && name.chars().all(allowed)
}

fn is_language_name(name: &str) -> bool {
    is_plain_name(name) && name.ends_with(".txt")
}

fn is_history_name(name: &str) -> bool {
    history::is_name(name) && is_plain_name(name)
}

// ---- reading -----------------------------------------------------------------------------------

pub fn read_file(path: &Path) -> Result<Backup, Problem> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)?.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes)?;
    parse(&bytes)
}

/// A part of the file: None when it is not there, an error when `read` cannot make sense of it.
fn part<T>(json: &Value, name: &str, read: impl Fn(&Value) -> Option<T>) -> Result<Option<T>, Problem> {
    json.get(name).map(|value| read(value).ok_or(Problem::Damaged)).transpose()
}

fn parse(bytes: &[u8]) -> Result<Backup, Problem> {
    if bytes.len() > MAX_BYTES {
        return Err(Problem::TooLarge);
    }
    // Editors put a mark in front of the text.
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let ours = |text: &[u8]| text.windows(FORMAT.len()).any(|part| part == FORMAT.as_bytes());
    let json: Value = serde_json::from_slice(bytes).map_err(|_| if ours(bytes) { Problem::Damaged } else { Problem::Foreign })?;
    if json["format"] != FORMAT {
        return Err(Problem::Foreign);
    }
    match json["version"].as_u64() {
        Some(1..=VERSION) => {}
        Some(VERSION..) => return Err(Problem::Newer),
        _ => return Err(Problem::Damaged),
    }
    // A newer version may know values that this one does not.
    let newer = json["app"].as_str().and_then(updater::version) > updater::version(env!("CARGO_PKG_VERSION"));
    read_parts(&json).map_err(|problem| if newer { Problem::Newer } else { problem })
}

fn read_parts(json: &Value) -> Result<Backup, Problem> {
    let devices = part(json, "devices", |value| value.is_object().then(|| value.clone()))?.unwrap_or_default();
    Ok(Backup {
        created: part(json, "created", |value| Some(value.as_str().filter(|text| has_shape(text, "dddd-dd-ddTdd:dd:dd"))?.to_owned()))?
            .ok_or(Problem::Damaged)?,
        preferences: part(json, "preferences", |value| Preferences::from_json(&Value::Null).restored(value).map(|_| value.clone()))?
            .unwrap_or_else(|| json!({})),
        ignored: part(&devices, "ignored", |value| value.as_str().map(str::to_owned))?,
        pointer: part(json, "pointer", read_pointer)?,
        remembered: part(&devices, "remembered", read_remembered)?,
        profiles: part(&devices, "profiles", |value| value.as_array()?.iter().map(read_profile).collect())?,
        history: part(json, "history", |value| read_named(value, is_history_name, read_points))?.unwrap_or_default(),
        languages: part(json, "languages", |value| read_named(value, is_language_name, |text| text.as_str().map(str::to_owned)))?
            .unwrap_or_default(),
    })
}

/// Entries by file name; none may have a name that is not one.
fn read_named<T>(value: &Value, is_name: fn(&str) -> bool, read: impl Fn(&Value) -> Option<T>) -> Option<BTreeMap<String, T>> {
    value.as_object()?.iter().map(|(name, entry)| Some((is_name(name).then(|| name.clone())?, read(entry)?))).collect()
}

fn read_points(value: &Value) -> Option<Vec<Point>> {
    value.as_array()?.iter().map(history::read_point).collect()
}

fn read_pointer(value: &Value) -> Option<PointerState> {
    let speed = i32::try_from(value["speed"].as_i64()?).ok()?;
    let range = pointer::SPEED_MIN..=pointer::SPEED_MAX;
    Some(PointerState { speed: range.contains(&speed).then_some(speed)?, precision: value["precision"].as_bool()? })
}

/// Whether nothing in `row` was dropped or replaced when it was read: `read` is what came of it.
/// The readers of GearBar's own files are lenient, a backup is not.
fn read_whole(row: &Value, read: &Value, names: &[&str]) -> bool {
    names.iter().all(|name| row.get(name).is_none_or(|value| read.get(name) == Some(value)))
}

fn read_profile(row: &Value) -> Option<DeviceProfile> {
    let profile = DeviceProfile::from_json(row)?;
    let read = profile.to_json();
    let names: Vec<&str> = read.as_object()?.keys().map(String::as_str).collect();
    (profile.is_sound() && read_whole(row, &read, &names)).then_some(profile)
}

fn read_remembered(value: &Value) -> Option<Vec<Value>> {
    let rows = value.as_array().filter(|rows| rows.len() <= remembered::MAX_DEVICES)?;
    for row in rows {
        // The key and the rank can change on the way: a device known under two keys becomes one.
        let read = remembered::encode(&[remembered::read_row(row)?.0], &[]);
        let ranked = row.get("online").is_none_or(Value::is_u64);
        if !ranked || !read_whole(row, &read[0], &["name", "via", "kind", "percent", "level", "hw_vid", "hw_pid"]) {
            return None;
        }
    }
    Some(rows.clone())
}

// ---- restoring ---------------------------------------------------------------------------------

/// Files changed by a restore as they were before, to put them back when a later step fails.
#[derive(Default)]
pub struct Undo(Vec<(PathBuf, Option<Vec<u8>>)>);

impl Undo {
    fn write(&mut self, path: PathBuf, bytes: &[u8]) -> std::io::Result<()> {
        let before = match std::fs::read(&path) {
            Ok(before) => Some(before),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(error),
        };
        if before.as_deref() != Some(bytes) {
            write_file(&path, bytes)?;
            self.0.push((path, before));
        }
        Ok(())
    }

    pub fn roll_back(self) {
        for (path, before) in self.0.into_iter().rev() {
            let _ = match before {
                Some(bytes) => write_file(&path, &bytes),
                None => std::fs::remove_file(&path),
            };
        }
    }
}

impl Backup {
    /// "2026-12-24 15:02".
    pub fn date(&self) -> String {
        self.created[..16].replace('T', " ")
    }

    pub fn device_count(&self) -> usize {
        remembered::decode(self.remembered.as_deref().unwrap_or_default()).0.len()
    }

    /// Puts the backup's files into `folder`: all of them, or none after an error.
    pub fn write_files(&self, folder: &Path) -> Result<Undo, Problem> {
        let mut undo = Undo::default();
        match self.try_write(folder, &mut undo) {
            Ok(()) => Ok(undo),
            Err(error) => {
                undo.roll_back();
                Err(error.into())
            }
        }
    }

    fn try_write(&self, folder: &Path, undo: &mut Undo) -> std::io::Result<()> {
        if let Some(profiles) = &self.profiles {
            let path = folder.join(setup::FILE);
            // Written by hand, beyond what the wizard makes: no copy holds these, so they stay.
            let own = setup::load_file(&path).into_iter().filter(|profile| !profile.is_sound());
            undo.write(path, &setup::encode(&profiles.iter().cloned().chain(own).collect::<Vec<_>>()))?;
        }
        if let Some(rows) = &self.remembered {
            undo.write(folder.join(remembered::FILE), &serde_json::to_vec(rows)?)?;
        }
        for (name, points) in &self.history {
            let path = folder.join(history::FOLDER).join(format!("{name}.json"));
            if *name == history::safe_name(support::PC_BATTERY) && path.exists() {
                continue;
            }
            let points = history::merged(&history::load_file(&path), points, history::now_ms());
            undo.write(path, history::to_json(&points).to_string().as_bytes())?;
        }
        for (name, text) in &self.languages {
            let path = folder.join(LANGUAGES).join(name);
            // A file that is not UTF-8 reads the same in the backup: it stays as the user saved it.
            if !std::fs::read(&path).is_ok_and(|now| String::from_utf8_lossy(&now) == *text) {
                undo.write(path, text.as_bytes())?;
            }
        }
        Ok(())
    }
}

// ---- Windows -----------------------------------------------------------------------------------

/// Asks for a file in a Windows dialog over the window `owner`: with `name` where to save, without
/// it what to open. None when the user cancels. For a thread of its own: the program goes on
/// meanwhile, and the dialog needs COM's own kind of thread.
pub fn ask_path(owner: isize, name: Option<&str>) -> Result<Option<PathBuf>, Problem> {
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
    unsafe {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let path = file_dialog(HWND(owner as _), name);
        if com {
            CoUninitialize();
        }
        match path {
            Ok(path) => Ok(Some(path)),
            Err(error) if error.code() == HRESULT::from_win32(ERROR_CANCELLED.0) => Ok(None),
            Err(error) => Err(Problem::Io(error.message())),
        }
    }
}

unsafe fn file_dialog(owner: HWND, name: Option<&str>) -> windows::core::Result<PathBuf> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::SIGDN_FILESYSPATH;
    unsafe {
        let dialog = prepare_dialog(name)?;
        dialog.Show(Some(owner))?;
        let text = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let path = PathBuf::from(HSTRING::from_wide(text.as_wide()).to_os_string());
        CoTaskMemFree(Some(text.0 as _));
        Ok(path)
    }
}

unsafe fn prepare_dialog(name: Option<&str>) -> windows::core::Result<IFileDialog> {
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::{
        FOLDERID_Documents, FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR, FileOpenDialog, FileSaveDialog, IShellItem, KF_FLAG_DEFAULT,
        SHGetKnownFolderItem,
    };
    unsafe {
        let kind = if name.is_some() { &FileSaveDialog } else { &FileOpenDialog };
        let dialog: IFileDialog = CoCreateInstance(kind, None, CLSCTX_INPROC_SERVER)?;
        dialog.SetOptions(dialog.GetOptions()? | FOS_FORCEFILESYSTEM | FOS_NOCHANGEDIR)?;
        dialog.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: w!("GearBar (*.json)"), pszSpec: w!("*.json") }])?;
        dialog.SetDefaultExtension(w!("json"))?;
        if let Ok(documents) = SHGetKnownFolderItem::<IShellItem>(&FOLDERID_Documents, KF_FLAG_DEFAULT, None) {
            let _ = dialog.SetFolder(&documents);
        }
        if let Some(name) = name {
            dialog.SetFileName(&HSTRING::from(name))?;
        }
        Ok(dialog)
    }
}

/// Opens the folder of the automatic copies in Explorer.
pub fn open_folder(owner: HWND) -> Result<(), Problem> {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let copies = folder()?.join(AUTOMATIC);
    std::fs::create_dir_all(&copies)?;
    let opened = unsafe { ShellExecuteW(Some(owner), w!("open"), &HSTRING::from(copies.as_os_str()), None, None, SW_SHOWNORMAL) };
    // Up to 32 it is an error code (ShellExecute dates from 16-bit Windows).
    if opened.0 as usize > 32 { Ok(()) } else { Err(std::io::Error::last_os_error().into()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder like GearBar's own, removed afterwards.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("gearbar-backup-test-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        /// With something of everything in it.
        fn filled(name: &str) -> Self {
            let folder = Self::new(name);
            let t = history::now_ms() - 60_000;
            folder.put(setup::FILE, &json!([profile()]).to_string());
            folder.put(remembered::FILE, &json!([device("bt:1", 0), device("mouse:1", 1)]).to_string());
            folder.put("history/bt_1.json", &json!([{ "t": t, "c": 40, "ch": 0 }, { "t": t + 1, "c": 39, "ch": 1 }]).to_string());
            folder.put("Languages/eo.txt", "@code = eo\nExit = Eliri\n");
            folder
        }

        fn put(&self, name: &str, text: &str) {
            write_file(&self.0.join(name), text.as_bytes()).unwrap();
        }

        /// Every file with its contents.
        fn state(&self) -> BTreeMap<PathBuf, Vec<u8>> {
            let mut state = BTreeMap::new();
            let mut folders = vec![self.0.clone()];
            while let Some(folder) = folders.pop() {
                for entry in std::fs::read_dir(folder).unwrap().flatten() {
                    if entry.path().is_dir() {
                        folders.push(entry.path());
                    } else {
                        state.insert(entry.path(), std::fs::read(entry.path()).unwrap());
                    }
                }
            }
            state
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn device(key: &str, online: u32) -> Value {
        json!({ "key": key, "name": key, "via": "Bluetooth", "kind": 1, "percent": 40, "level": "", "hw_vid": 1, "hw_pid": 2, "online": online })
    }

    fn profile() -> Value {
        json!({ "key": "setup:1", "name": "Mine", "vid": 0x1234, "pid": 0x5678, "page": 0xFF00, "usage": 1, "iface": -1, "kind": "feature",
            "report_id": 3, "offset": 4, "scale": 0.8333333333333334, "device_kind": "mouse" })
    }

    fn settings() -> Settings {
        let mut preferences = Preferences::load(true);
        preferences.set_custom_name("mouse:1", "Desk mouse");
        preferences.low_battery = 25;
        preferences.update_tried = "1.5.0".into();
        let look = gearbar::lighting::Look::UNTOUCHED;
        preferences.lights.insert("light:1".into(), look);
        Settings { preferences: preferences.to_json(), ignored: "1234:5678".into(), pointer: PointerState { speed: 7, precision: false } }
    }

    fn json_of(folder: &Folder) -> Value {
        serde_json::from_slice(&content(&folder.0, &settings()).unwrap()).unwrap()
    }

    fn refused(json: &Value) -> Option<Problem> {
        parse(json.to_string().as_bytes()).err()
    }

    #[test]
    fn everything_comes_back() {
        let from = Folder::filled("from");
        let backup = parse(&content(&from.0, &settings()).unwrap()).unwrap();
        assert_eq!((backup.device_count(), backup.date().len()), (2, 16));
        assert_eq!((backup.ignored.as_deref(), backup.pointer), (Some("1234:5678"), Some(PointerState { speed: 7, precision: false })));
        let preferences = Preferences::load(true).restored(&backup.preferences).unwrap();
        assert_eq!((preferences.names["mouse:1"].as_str(), preferences.low_battery), ("Desk mouse", 25));
        assert_eq!((preferences.lights.len(), preferences.update_tried.as_str()), (1, ""));

        let to = Folder::new("to");
        backup.write_files(&to.0).unwrap();
        let (mut before, mut after) = (json_of(&from), json_of(&to));
        for json in [&mut before, &mut after] {
            json["created"] = Value::Null;
        }
        assert_eq!(before, after);
        assert_eq!(from.state().len(), to.state().len());
    }

    #[test]
    fn a_restore_adds_to_history_and_languages() {
        let from = Folder::filled("merge-from");
        let backup = parse(&content(&from.0, &settings()).unwrap()).unwrap();
        let to = Folder::new("merge-to");
        to.put("history/bt_1.json", &json!([{ "t": history::now_ms() - 5, "c": 30, "ch": 0 }]).to_string());
        to.put("history/other.json", "[]");
        to.put("Languages/mine.txt", "@code = xx\n");
        backup.write_files(&to.0).unwrap();
        let levels: Vec<i32> = history::load_file(&to.0.join("history/bt_1.json")).iter().map(|point| point.c).collect();
        assert_eq!(levels, [40, 39, 30]);
        assert!(to.0.join("history/other.json").exists() && to.0.join("Languages/mine.txt").exists());
    }

    #[test]
    fn a_restore_leaves_what_belongs_to_this_pc() {
        let points = |c: i32| json!([{ "t": history::now_ms() - 5, "c": c, "ch": 0 }]).to_string();
        let from = Folder::filled("pc-from");
        from.put("history/system_battery.json", &points(90));
        let backup = parse(&content(&from.0, &settings()).unwrap()).unwrap();
        let to = Folder::new("pc-to");
        to.put("history/system_battery.json", &points(20));
        let mut by_hand = profile();
        (by_hand["key"], by_hand["report_id"]) = (json!("setup:hand"), json!(0x44));
        let mut replaced = profile();
        replaced["key"] = json!("setup:old");
        to.put(setup::FILE, &json!([by_hand, replaced]).to_string());
        backup.write_files(&to.0).unwrap();
        assert_eq!(history::load_file(&to.0.join("history/system_battery.json"))[0].c, 20);
        let keys: Vec<String> = setup::load_file(&to.0.join(setup::FILE)).into_iter().map(|profile| profile.key).collect();
        assert_eq!(keys, ["setup:1", "setup:hand"]);
        // On a PC without a history of its own it comes back.
        let empty = Folder::new("pc-empty");
        backup.write_files(&empty.0).unwrap();
        assert_eq!(history::load_file(&empty.0.join("history/system_battery.json"))[0].c, 90);
    }

    #[test]
    fn what_is_no_file_does_not_spoil_a_copy() {
        let folder = Folder::filled("folders");
        for name in ["Languages/old.txt", "history/old.json"] {
            std::fs::create_dir_all(folder.0.join(name)).unwrap();
        }
        let json = json_of(&folder);
        assert_eq!((json["languages"].as_object().unwrap().len(), json["history"].as_object().unwrap().len()), (1, 1));
        // A file that cannot be read is an error, not an empty list.
        std::fs::remove_file(folder.0.join(setup::FILE)).unwrap();
        std::fs::create_dir_all(folder.0.join(setup::FILE)).unwrap();
        assert!(matches!(content(&folder.0, &settings()), Err(Problem::Io(_))));
    }

    #[test]
    fn a_failed_restore_changes_nothing() {
        let from = Folder::filled("fail-from");
        let backup = parse(&content(&from.0, &settings()).unwrap()).unwrap();
        let to = Folder::new("fail-to");
        to.put(setup::FILE, "[]");
        // A folder where the last file has to go.
        std::fs::create_dir_all(to.0.join("Languages/eo.txt")).unwrap();
        let before = to.state();
        assert!(matches!(backup.write_files(&to.0), Err(Problem::Io(_))));
        assert_eq!(to.state(), before);
        // The same when a step after the files fails.
        std::fs::remove_dir(to.0.join("Languages/eo.txt")).unwrap();
        backup.write_files(&to.0).unwrap().roll_back();
        assert_eq!(to.state(), before);
    }

    #[test]
    fn foreign_newer_and_broken_files_are_refused() {
        let folder = Folder::filled("refuse");
        let good = json_of(&folder);
        assert_eq!(refused(&good), None);
        assert_eq!(parse(b"").err(), Some(Problem::Foreign));
        assert_eq!(parse(b"\x89PNG").err(), Some(Problem::Foreign));
        assert_eq!(refused(&json!({ "format": "other", "version": 1 })), Some(Problem::Foreign));
        let text = good.to_string();
        assert_eq!(parse(&text.as_bytes()[..text.len() - 5]).err(), Some(Problem::Damaged));
        assert!(parse(format!("\u{FEFF}{text}").as_bytes()).is_ok());
        assert_eq!(parse(&vec![b' '; MAX_BYTES + 1]).err(), Some(Problem::TooLarge));

        let changed = |pointer: &str, value: Value| {
            let mut json = good.clone();
            *json.pointer_mut(pointer).unwrap() = value;
            refused(&json)
        };
        assert_eq!(changed("/version", json!(2)), Some(Problem::Newer));
        // A value that only a newer version knows.
        let mut json = good.clone();
        json["preferences"]["strip_style"] = json!("huge");
        assert_eq!(refused(&json), Some(Problem::Damaged));
        json["app"] = json!("99.0.0");
        assert_eq!(refused(&json), Some(Problem::Newer));
        for (pointer, value) in [
            ("/version", json!(0)),
            ("/version", json!("1")),
            ("/created", json!("yesterday")),
            ("/preferences", json!(null)),
            ("/preferences/widget", json!("yes")),
            ("/devices", json!([])),
            ("/devices/ignored", json!(5)),
            ("/devices/remembered", json!({})),
            ("/devices/remembered/0/percent", json!(101)),
            ("/devices/remembered/0/kind", json!(99)),
            ("/devices/remembered/0/hw_vid", json!("1")),
            ("/devices/remembered/0/hw_vid", json!(70_000)),
            ("/devices/remembered/0/online", json!("first")),
            ("/devices/profiles/0/vid", json!(70_000)),
            ("/devices/profiles/0/report_id", json!(300)),
            ("/devices/profiles/0/report_id", json!(9)),
            ("/devices/profiles/0/kind", json!("output")),
            ("/devices/profiles/0/scale", json!(-1.0)),
            // A lighting chip, which the wizard never reads.
            ("/devices/profiles/0/vid", json!(0x048D)),
            ("/history/bt_1/0/c", json!(200)),
            ("/history/bt_1/0/ch", json!("no")),
            ("/history/bt_1", json!("points")),
            ("/languages", json!([])),
            ("/languages/eo.txt", json!(1)),
            ("/pointer/speed", json!(21)),
            ("/pointer/precision", json!(1)),
        ] {
            assert_eq!(changed(pointer, value.clone()), Some(Problem::Damaged), "{pointer} = {value}");
        }
    }

    #[test]
    fn missing_parts_and_unknown_ones_do_no_harm() {
        let backup = json!({ "format": FORMAT, "version": 1, "created": "2026-12-24T15:02:03", "later": { "a": 1 } });
        let backup = parse(backup.to_string().as_bytes()).unwrap();
        assert_eq!(backup.date(), "2026-12-24 15:02");
        assert!(backup.ignored.is_none() && backup.pointer.is_none() && backup.remembered.is_none());
        let folder = Folder::filled("missing");
        let before = folder.state();
        backup.write_files(&folder.0).unwrap();
        assert_eq!(folder.state(), before);
        let mut now = Preferences::load(true);
        now.low_battery = 5;
        assert_eq!(now.restored(&backup.preferences).unwrap().to_json(), now.to_json());
    }

    #[test]
    fn names_lead_nowhere_else() {
        let folder = Folder::new("names");
        for name in [
            "..\\eo.txt",
            "../eo.txt",
            "a/eo.txt",
            "C:eo.txt",
            "C:\\eo.txt",
            "\\\\pc\\eo.txt",
            "eo.txt:x.txt",
            "..",
            ".txt",
            "",
            "eo.exe",
            "eo.txt.",
            "eo.txt ",
            "a\n.txt",
            "a\0.txt",
            "nul.txt",
            "CON.x.txt",
            "Com1.txt",
            "LPT\u{b9}.txt",
        ] {
            let mut json = json_of(&folder);
            json["languages"] = json!({ name: "" });
            assert_eq!(refused(&json), Some(Problem::Damaged), "{name:?}");
        }
        for name in ["..", "../x", "a\\b", "a.b", "", "C:", "con", "x y"] {
            let mut json = json_of(&folder);
            json["history"] = json!({ name: [] });
            assert_eq!(refused(&json), Some(Problem::Damaged), "{name:?}");
        }
        assert!(
            is_language_name("Мой перевод (2).txt")
                && is_language_name("commons.txt")
                && is_language_name("coma.txt")
                && is_history_name("bt_1-a")
        );
    }

    /// Sets both file dialogs up without showing them.
    #[test]
    fn file_dialogs_are_accepted_by_windows() {
        use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize};
        let ready = std::thread::spawn(|| unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).unwrap();
            let named = {
                let name = prepare_dialog(Some("GearBar-backup.json")).unwrap().GetFileName().unwrap();
                let text = name.to_string().unwrap();
                CoTaskMemFree(Some(name.0 as _));
                text
            };
            let open = prepare_dialog(None).map(drop);
            CoUninitialize();
            (named, open)
        });
        assert_eq!(ready.join().unwrap(), ("GearBar-backup.json".to_string(), Ok(())));
        assert!(has_shape(&suggested_name(), "GearBar-backup-dddd-dd-dd.json"));
    }

    #[test]
    fn five_automatic_copies_stay() {
        let folder = Folder::filled("rotate");
        let name = |day: u32| format!("backups/GearBar-automatic-2020-01-{day:02}-120000-000.json");
        for day in 1..=7 {
            folder.put(&name(day), "{}");
        }
        let others = [
            "backups/GearBar-backup-2020-01-01.json",
            "backups/GearBar-automatic-2020-01-01-120000-000 (2).json",
            "backups/GearBar-automatic-2020-01-01-120000-000.json.txt",
            "backups/GearBar-automatic-2020-01-aa-120000-000.json",
            "backups/notes.txt",
        ];
        for other in others {
            folder.put(other, "mine");
        }
        let copy = save_automatic(&folder.0, &settings()).unwrap();
        assert!(is_automatic(&copy) && read_file(&copy).is_ok());
        remove_old(&folder.0, &copy);
        let left = (1..=7).filter(|day| folder.0.join(name(*day)).exists()).collect::<Vec<_>>();
        assert_eq!(left, [4, 5, 6, 7]);
        assert!(copy.exists() && others.iter().all(|other| folder.0.join(other).exists()));
        // The newest one stays even when the clock was set back.
        remove_old(&folder.0, &folder.0.join(name(4)));
        assert!(folder.0.join(name(4)).exists() && copy.exists());
    }
}
