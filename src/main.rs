#![windows_subsystem = "windows"]
#![allow(non_snake_case)] // the binary is named GearBar.exe

mod acrylic;
mod anim;
mod app_icon;
mod backup;
mod chart;
mod compatible;
mod dpi;
mod estimate;
mod fluent;
mod flyout;
mod frame;
#[cfg(test)]
mod frame_capture;
mod hid_wake;
mod history;
mod hover_card;
mod key_input;
mod lighting_window;
mod preferences;
mod raw_wake;
mod remembered;
#[cfg(test)]
mod render_test;
mod settings_window;
mod setup;
mod slider;
mod soft_shadow;
mod strip;
mod support;
mod taskbar;
mod theme;
mod tooltip;
mod updater;

use gearbar::i18n;

fn main() {
    let mode = std::env::args().nth(1);
    if matches!(mode.as_deref(), Some("--languages" | "--scan")) {
        unsafe {
            let _ = windows::Win32::System::Console::AttachConsole(u32::MAX);
        }
    }
    if mode.as_deref() == Some("--languages") {
        for (code, source) in i18n::BUILT_IN {
            println!("{code}\t{}", i18n::parse(source).name);
        }
        return;
    }
    i18n::set_language("auto");
    gearbar::device::set_setup_poll(setup::poll);
    if mode.as_deref() == Some("--scan") {
        for reading in compatible::poll() {
            println!("{}\t{}\t{}", reading.name, reading.status_text(), reading.via);
        }
    } else {
        taskbar::run(mode.as_deref() == Some("--demo"), mode.as_deref() == Some("--exit"), mode.as_deref() == Some("--updated"));
    }
}
