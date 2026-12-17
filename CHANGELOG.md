# Changelog

All notable changes to GearBar are documented here.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project uses
[Semantic Versioning](https://semver.org/). Each section below becomes the description of the
matching GitHub release.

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

[1.4.7]: https://github.com/vdgmstd/Gearbar/releases/tag/v1.4.7
