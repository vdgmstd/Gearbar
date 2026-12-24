# Changelog

All notable changes to GearBar are documented here.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project uses
[Semantic Versioning](https://semver.org/). Each section below becomes the description of the
matching GitHub release.

## [Unreleased]

## [1.7.4] - 2026-12-24

Lighting for keyboards, mice and cases, automatic updates, and a backup of everything you set up.

> Versions up to 1.4.7 cannot update themselves: install this one by hand once. Your settings stay.

### Added

- **Lighting**: control the lights of keyboards, mice, motherboards, case fans and hubs. The flyout has a switch for all of
  them and opens a window that shows them on a small moving picture of the desk: switch, brightness, any colour, ready
  colours, breathing and rainbow, for one light or all at once. The choice is remembered and shown again after a restart,
  after sleep and when a device comes back.
- **Light scenes** GearBar draws itself, one picture over the keyboard, the mouse and the case: *Aurora*, *Campfire*,
  *Ocean*, *Thunderstorm*, *Fireflies*, *Comet*, *Heartbeat*, *Sky* (follows the time of day) and *Charge level* (shows
  the lowest battery), plus a *Wave*. Each has a speed and can be shown in a picked colour. For Razer devices and Windows
  Dynamic Lighting; they move while GearBar runs.
- The scene *Key presses*: keys flare up when they are pressed, on keyboards with a light under each key. GearBar listens to
  the keyboard only while it is on and stores nothing of it.
- Lighting drivers for Windows Dynamic Lighting, Razer, ASUS ROG / TUF, SteelSeries, Logitech G, NZXT, Lian Li,
  Cooler Master and HyperX. Confirmed on a Razer BlackWidow V4 Pro, a Razer Basilisk V3 Pro and a Gigabyte
  B850M EAGLE WIFI7; the others wait for a confirmation on hardware.
- **Automatic updates** from GitHub releases, checked against the release's SHA-256 list, for the installed and the
  portable version. Checking and installing can be switched off separately in *Settings → System*.
- **Backup and restore** in *Settings → Backup*: one file with the devices, their names, icons and lighting, all
  settings, battery history, language files and the pointer settings. It is taken over without a restart, also on another
  PC. GearBar saves a copy by itself before a restore and before an update and keeps the last five.

### Changed

- The windows have the same background as Windows 11's own panels (quick settings, calendar), in the light and in the
  dark theme, over any wallpaper. With *Transparency effects* off they use the solid colours Windows uses then.

### Fixed

- The box for renaming a device and the icon search stayed blank until something was typed.
- ASUS ROG / TUF mice always showed as asleep on their receiver and not at all on the cable.
- Settings longer than about 1000 characters were read as missing and replaced with the defaults.
- The flyout closed when a slider was dragged past its edge.
- A pinned flyout kept the mouse to itself, so GearBar's other windows did not react.

## [1.4.7] - 2026-12-17

First public release of GearBar on GitHub: wireless device batteries right on the Windows taskbar.

### Highlights

- **Taskbar widget** next to the system tray: one battery per device, drawn as a battery, a percentage or both,
  with a charging bolt and color levels. It can sit left or right on each monitor.
- **Device flyout** with Fluent / acrylic styling: devices grouped by Audio, Mice and keyboards and Game controllers,
  with charging state, estimated time left, rename, custom icons, hide from the taskbar and drag-to-reorder.
- **Audio controls**: mute headphones and microphone per device, and *Fix Bluetooth sound quality*, which keeps
  Bluetooth headphones in high-quality stereo instead of hands-free mode.
- **Mouse controls**: pointer speed and *Enhance pointer precision* right in the flyout.
- **Battery history** charts (day / week / month) and **low-battery notifications** (5-25 %).
- **About 100 native drivers** reading devices over HID, Bluetooth LE and XInput: Logitech (HID++, LIGHTSPEED, G HUB),
  Razer, SteelSeries, HyperX, Corsair, ASUS ROG, Sony, Apple AirPods, Keychron, AULA, AJAZZ, MCHOSE, VXE / ATK,
  Endgame Gear, ZOWIE and many more, plus a generic Bluetooth / HID fallback.
- **Add wireless device** wizard that learns the battery report of an unknown device, and **Copy device report**
  for bug reports.
- **22 languages**, light and dark themes, *Start with Windows*, per-user installer without admin rights,
  and a portable single executable. No telemetry, no accounts, no background services.

### Changed

- Moved to Rust **1.100** (edition 2024); the toolchain is pinned in `rust-toolchain.toml`.
- The whole code base is formatted with `rustfmt` and passes `clippy` with warnings denied.
- Removed unused drawing helpers, constants and legacy code paths.
- Installer and executable metadata now name the author and the new repository.

### Added

- CI on every push and pull request: rustfmt, clippy, tests and a Windows build.
- Automatic GitHub releases from version tags with installer, portable executable and SHA-256 checksums.
- Conventional Commits check on pull requests, Dependabot for Cargo and GitHub Actions.
- README in English and Russian with screenshots and the device coverage table.
- GPL-3.0-or-later `LICENSE` and a `NOTICE` crediting the author and the protocol references.

[Unreleased]: https://github.com/vdgmstd/Gearbar/compare/v1.7.4...develop
[1.7.4]: https://github.com/vdgmstd/Gearbar/releases/tag/v1.7.4
[1.4.7]: https://github.com/vdgmstd/Gearbar/releases/tag/v1.4.7
