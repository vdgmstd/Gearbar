#![cfg(windows)]

pub mod audio;
pub mod audio_endpoints;
pub mod battery;
pub mod ble;
pub mod bt_link;
pub mod device;
pub mod device_icons;
pub mod drivers;
pub mod hid;
pub mod i18n;
pub mod icons;
pub mod lighting;
pub mod pointer;
pub mod tray_probe;
pub mod ui_fonts;
pub mod util;

mod report {
    pub fn clean_name(name: &str) -> String {
        let clean: String = name.chars().filter(|character| !character.is_control()).collect();
        let clean = clean.trim();
        if clean.chars().any(char::is_alphanumeric) { clean.to_owned() } else { String::new() }
    }
}
