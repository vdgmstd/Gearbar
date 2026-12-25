<div align="center">

<img src="docs/icon.png" width="96" alt="GearBar icon">

# GearBar

**Wireless device batteries right on the Windows taskbar.**

Headsets, mice, keyboards, controllers and earbuds: see every charge level at a glance,
without vendor apps running in the background.

[![CI](https://img.shields.io/github/actions/workflow/status/vdgmstd/Gearbar/ci.yml?branch=master&label=CI&logo=github)](https://github.com/vdgmstd/Gearbar/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/actions/workflow/status/vdgmstd/Gearbar/release.yml?label=release%20build&logo=github)](https://github.com/vdgmstd/Gearbar/actions/workflows/release.yml)
[![Latest release](https://img.shields.io/github/v/release/vdgmstd/Gearbar?label=latest&color=2ea44f)](https://github.com/vdgmstd/Gearbar/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/vdgmstd/Gearbar/total?color=2ea44f)](https://github.com/vdgmstd/Gearbar/releases)
<br>
[![Windows 10 | 11](https://img.shields.io/badge/Windows-10%20%7C%2011%20x64-0078D6?logo=windows&logoColor=white)](#installation)
[![Rust 1.100+](https://img.shields.io/badge/Rust-1.100%2B-B7410E?logo=rust&logoColor=white)](rust-toolchain.toml)
[![Clippy](https://img.shields.io/badge/lint-clippy%20%E2%9C%93-B7410E?logo=rust&logoColor=white)](#building-from-source)
[![Conventional Commits](https://img.shields.io/badge/commits-conventional-FE5196?logo=conventionalcommits&logoColor=white)](https://www.conventionalcommits.org)
[![License: GPL-3.0-or-later](https://img.shields.io/badge/license-GPL--3.0--or--later-blue)](LICENSE)

**English** · [Русский](README.ru.md)

<br>

<img src="docs/screenshots/taskbar.png" alt="GearBar widget on the Windows taskbar">

<br><br>

<img src="docs/screenshots/flyout-dark.png" width="400" alt="GearBar flyout, dark theme">
&nbsp;&nbsp;
<img src="docs/screenshots/flyout-light.png" width="400" alt="GearBar flyout, light theme">

</div>

---

## Contents

- [Features](#features)
- [Installation](#installation)
- [Usage](#usage)
- [Device coverage](#device-coverage)
- [Troubleshooting](#troubleshooting)
- [Privacy](#privacy)
- [Building from source](#building-from-source)
- [License](#license)

## Features

| | |
|---|---|
| 🔋 **Taskbar widget** | One battery per device next to the system tray: as a battery icon, a percentage or both, with a charging bolt and color levels. Left or right side, per monitor. |
| 🪟 **Native flyout** | Fluent / acrylic panel in the Windows 11 style, light and dark. Devices are grouped into *Audio*, *Mice and keyboards* and *Game controllers*. |
| ⏱️ **Time left** | Estimated runtime and charge time learned from each device's own discharge history. |
| 📈 **Battery history** | Day / week / month charts per device, kept locally. |
| 🔔 **Low-battery alerts** | One Windows notification per discharge at 5, 10, 15, 20 or 25 %. |
| 🎧 **Audio controls** | Mute headphones and microphone per device, allow or block them in Windows. *Fix Bluetooth sound quality* keeps Bluetooth headphones in stereo instead of hands-free mode. |
| 🖱️ **Mouse controls** | Pointer speed and *Enhance pointer precision* right under the mouse. |
| 💡 **Lighting** | Switch, brightness, any colour, breathing, rainbow, scenes such as an aurora or a campfire, and keys that flare up as you type, for keyboards, mice, motherboards, case fans and hubs, one by one or all at once, without vendor software. See [which devices](#lighting). |
| ✏️ **Make it yours** | Rename devices, pick icons, hide devices from the taskbar, drag to reorder, join two connections of one device. |
| 🧩 **About 100 native drivers** | HID, Bluetooth LE and XInput readers for Logitech, Razer, SteelSeries, HyperX, Corsair, ASUS ROG, Sony, AirPods, Keychron and many more, plus a generic fallback. |
| ➕ **Add wireless device** | A guided setup that learns the battery report of a device GearBar does not know yet. |
| 🔄 **Updates** | New releases are announced; with your OK GearBar downloads one from GitHub, checks it and installs it, showing its progress. |
| 🌍 **22 languages** | Follows the Windows display language; your own translations can be dropped in. |
| 🪶 **Lightweight** | A single ~3 MB executable written in Rust. No runtime, no services, no telemetry. |

## Installation

1. Open the [**latest release**](https://github.com/vdgmstd/Gearbar/releases/latest).
2. Download one of:
   - **`GearBar-Setup.exe`**: installer. Installs per user into `%LOCALAPPDATA%\Programs\GearBar` (no admin rights),
     adds a Start menu entry and turns on *Start with Windows*.
   - **`GearBar.exe`**: portable. Run it from any folder.
3. Start GearBar. The widget appears next to the system tray.

> [!NOTE]
> The executables are not code-signed yet, so Windows SmartScreen may show *Windows protected your PC*.
> Click **More info → Run anyway**. You can check the files against `SHA256.txt` from the same release:
>
> ```powershell
> Get-FileHash .\GearBar-Setup.exe -Algorithm SHA256
> ```

**Requirements:** Windows 10 or 11 (x64). Vendor software is not required; GearBar talks to the devices directly.

## Usage

### Taskbar widget

<img src="docs/screenshots/hover-card.png" width="380" align="right" alt="Hover card">

- **Hover** a battery to see the device name, state and exact level.
- **Click** the widget (left or right button) to open the flyout.
- **Drag** devices on the widget to change their order.
- Choose the side of the tray for each monitor in *Settings → Taskbar*.

<br clear="right">

### Flyout

<img src="docs/screenshots/flyout-controller.png" width="360" align="right" alt="Flyout with a game controller">

Each device row shows the icon, name, state (*Charging*, *On battery*, *Low battery*, *asleep*) and the battery. Next to it:

| Button | What it does |
|---|---|
| ⌄ | Expands the device: audio buttons, mouse settings, *Turn off* / *Remove* for Bluetooth controllers |
| ✏️ | Rename the device and choose its icon |
| 👁 | Show or hide the device on the taskbar widget |
| Row | Clicking the device itself opens its battery history (day / week / month) |

At the bottom of the flyout:

- **Refresh devices**: reads all devices now.
- **Add wireless device**: guided setup for an unsupported device (see below).
- **Settings**: opens the settings window.
- **📌 Pin** keeps the flyout open while you work.

<img src="docs/screenshots/lighting.png" width="640" alt="Lighting window">

**Lighting** switches all lights off and on. *Set up lighting* opens a window with every light GearBar can control:
brightness, colour, effects and scenes, shown on a small moving picture of your desk, for one light or for all at once.
GearBar remembers what you chose and shows it again after a restart, after sleep and when a device comes back; lights you
never touched are left alone.

*Scenes* and *Wave* are one picture over all your lights: a comet leaves the keyboard, passes the mouse and ends in the
case. *Sky* follows the time of day, *Charge level* shows the lowest battery of your devices, and with *Key presses* the keys of
a keyboard with a light under each key flare up as you type. Every scene has a speed, and can be shown in a colour you pick.
GearBar draws them, so they move only while it runs; when it closes, one of their colours stays. They work on Razer devices and on everything with Windows
Dynamic Lighting. A maker's program that lights the same device, such as Razer Synapse, can interfere.

Would you rather leave the lights to another program? Switch off *Settings → Lighting → Control the lighting*: GearBar then
neither looks for lights nor touches them, and the section disappears. What you chose is back when you switch it on again.

*Disconnected devices* keeps the last known level of devices that are switched off.

<br clear="right">

### Settings

<img src="docs/screenshots/settings.png" width="360" align="right" alt="Settings window">

| Section | Options |
|---|---|
| **Taskbar** | Show on the taskbar · widget style (*Battery*, *Percent*, *Both*) · show offline devices · devices kept when none is online · position per display |
| **Appearance** | Light / dark mode · language (*Automatic* follows Windows) |
| **Notifications** | Low-battery threshold: 5 / 10 / 15 / 20 / 25 % |
| **Bluetooth** | *Fix Bluetooth sound quality* |
| **Lighting** | *Control the lighting*: off, GearBar leaves all lights alone |
| **Backup** | Save a copy · restore from a copy · folder with the automatic copies |
| **System** | Start with Windows · updates (check by itself, check now) · *Copy device report* · exit |

<br clear="right">

### Backup and restore

*Settings → Backup → Save a copy* writes one JSON file with your devices (names, icons, order, lighting, devices added by
hand, last levels), all settings, the battery history, your own language files and Windows' pointer speed and precision.

*Restore from a copy* checks the file, asks, and puts it in place without a restart, also on another PC. Lights the copy
does not mention stay as they are, and its battery history is added to the one already there. The copy holds the names of
your devices and monitors in plain text.

Before a restore and before an update GearBar saves a copy by itself and keeps the newest one; *Open folder* shows it.

### Adding an unknown device

<img src="docs/screenshots/icon-picker.png" width="300" align="right" alt="Icon picker">

If your device is not listed, click **Add wireless device** in the flyout. GearBar asks you to unplug and plug the
receiver back in, finds the device's battery report and adds it.

If that does not work, open **Settings → Copy device report** and paste it into a
[new issue](https://github.com/vdgmstd/Gearbar/issues/new). The report lists the connected HID devices
(names, vendor / product IDs, report sizes) and a 10-second listen-only capture of their vendor reports;
nothing is sent to the devices.

<br clear="right">

### Languages

GearBar ships with 22 languages: Čeština, Deutsch, English, Español, Français, Bahasa Indonesia, Italiano, Magyar,
Nederlands, Polski, Português (Brasil), Română, Svenska, Tiếng Việt, Türkçe, Русский, Українська, ไทย, 日本語,
한국어, 简体中文 and 繁體中文.

To add or fix a translation, copy [`lang/en.txt`](lang/en.txt), translate the right-hand side of each line and put
the file into `%LOCALAPPDATA%\GearBar\Languages`. A file with the same `@code` as a built-in language overrides it.
Pull requests with new languages are welcome.

### Command line

| Command | Description |
|---|---|
| `GearBar.exe` | Start GearBar (or open the flyout of the running instance) |
| `GearBar.exe --scan` | Print every detected device with its level and connection to the console |
| `GearBar.exe --demo` | Start with sample devices, without saving any settings |
| `GearBar.exe --languages` | List the built-in languages |
| `GearBar.exe --exit` | Close the running instance |

### Where data is stored

Everything stays on your PC: battery history, last readings, devices added by hand, your language files and the automatic
copies (`backups`) in `%LOCALAPPDATA%\GearBar`, settings in the registry under `HKEY_CURRENT_USER\Software\GearBar`.
Uninstalling from *Settings → Apps* removes the program; delete that folder and that key to remove the data too.

## Device coverage

GearBar reads devices directly over their 2.4 GHz receivers, USB cables, Bluetooth and XInput.
The table lists the families with dedicated drivers; detailed notes per model are in
[DEVICE-COVERAGE.md](DEVICE-COVERAGE.md).

| | Brand | Models |
|:---:|---|---|
| 🎧 | **Logitech / ASTRO** | G435 · G321 · G533 · G535 · G735 · G930 · PRO X Wireless · PRO X 2 LIGHTSPEED · G522 · ASTRO A50 Gen 4 / Gen 5 / A50 X · ASTRO A20 X |
| 🎧 | **Razer** | Kraken V3 Pro · Kraken V4 / V4 Pro · BlackShark V2 Pro (PC & PlayStation) · BlackShark V3 / V3 X / V3 Pro · Barracuda X · Barracuda X Chroma · Nari |
| 🎧 | **HyperX** | Cloud Alpha Wireless · Cloud Alpha 2 · Cloud II Wireless · Cloud II Core · Cloud III / III S Wireless · Cloud Flight |
| 🎧 | **SteelSeries** | Arctis Nova family · Arctis 1 / 7 / 9 / Pro Wireless · GameBuds |
| 🎧 | **Corsair** | Void / Void Pro / Void Elite · HS70 / HS70 Pro · HS80 MAX · Virtuoso |
| 🎧 | **Sony** | INZONE H5 · PULSE 3D · over Bluetooth, each bud and the case: WF-1000XM3 / XM4 / XM5 · LinkBuds · LinkBuds S · WF-C500 / C510 / C700N / C710N · WF-SP800N; headphones WH-1000XM2 … XM6 · WH-CH720N · ULT WEAR · WI-C100 · WI-SP600N |
| 🎧 | **More headsets** | Audeze Maxwell / Maxwell 2 · JBL Quantum 800 · Turtle Beach Atlas Air · ROCCAT Syn Max Air · Fractal Design Scape · ASUS ROG Pelta · Jabra (Link 390) · MCHOSE V9 Pro / V9 Pro 2 / X9 · ATK Mercury M1 |
| 🎵 | **Earbuds** | Apple AirPods & Beats · Motorola Moto Buds · any Bluetooth earbuds that report battery to Windows |
| 🖱️ | **Logitech** | HID++ mice and keyboards on Unifying, Bolt, LIGHTSPEED and Nano receivers, wired or Bluetooth (e.g. G305, PRO X2 SUPERSTRIKE), with no per-model list · Logitech G HUB |
| 🖱️ | **Razer** | Wireless mice, keyboards and HyperSpeed dongles on the Razer protocol |
| 🖱️ | **SteelSeries** | Aerox 3 / 5 / 9 Wireless · Prime Wireless · Rival 650 |
| 🖱️ | **Corsair · HyperX** | Corsair Slipstream mice · HyperX Pulsefire |
| 🖱️ | **ASUS ROG / TUF** | Harpe Ace · Strix Impact II · other ROG / TUF wireless mice · ROG Omni receiver |
| 🖱️ | **Esports mice** | Endgame Gear OP1w / XM2w 4K · BenQ ZOWIE DW series · Pulsar X2 V2 · LAMZU · WLMOUSE Beast X · G-Wolves HTS · Hitscan Hyperlight · Ninjutso Sora V2 · RAWM Leviathan V4 · NZXT Lift Elite · FNATIC BOLT |
| 🖱️ | **VXE / ATK** | VXE R1 family · ATK A9 · ATK X1 · ATK N9 Pro / N9 Ultra |
| 🖱️ | **More mice** | AJAZZ AJ139 / AJ159 / AJ179 family · Attack Shark X1 / X11 · AULA X9 / V9 · MCHOSE K7 / L7 / M7 / A7 / G3 · Darmoshark M3 / M3S / M3 PRO · Redragon M913 / M915 / M602-KS / M690 Pro · Rapoo · Incott · Machenike L7 · DAREU EM901X · Fantech Raigor III · Delux M800 Pro / M900 · EWEADN X23 Pro · IPI PIAO · Niceboy MW400 |
| ⌨️ | **Keyboards** | Keychron (Keychron Link) · Keychron Nape Pro · AULA F75 / F75 Max / F87 / F99 / F108 · AJAZZ AK820 MAX · EPOMAKER EA75 · MCHOSE · DAREU EK75 Pro · MageGee Light87 · Yunzii B87 · VGN / Evision · Cidoo QK61 V2 · SteelSeries Apex Pro TKL Wireless |
| 🎮 | **Controllers** | Xbox controllers · DualShock 4 · DualSense / DualSense Edge · 8BitDo Ultimate 2 · Flydigi Apex 6 / Vader 5 Pro · GameSir G7 Pro 8K · BETOP BTP-KP70A · Steam Controller |
| 🎙️ | **Microphones** | Hollyland LARK A2 |
| 🔵 | **Any device** | Bluetooth devices with a standard battery service (HFP / GATT) · HID devices with a standard battery usage |

### Lighting

✅ confirmed on hardware · 🧪 written from public protocol descriptions, waiting for a confirmation

| | Brand | Devices |
|:---:|---|---|
| ✅ | **Razer** | BlackWidow V4 Pro · Basilisk V3 Pro |
| 🧪 | **Razer** | about 90 more keyboards, mice, mats and docks with Chroma · older Chroma devices (BlackWidow Chroma, Mamba, Naga Chroma, Firefly...) · Kraken V3 / V3 X / V3 HyperSense · Kraken Kitty V2 Pro |
| ✅ | **Windows Dynamic Lighting** | Gigabyte B850M EAGLE WIFI7 with its case fans |
| 🧪 | **Windows Dynamic Lighting** | any other motherboard, keyboard, mouse or strip listed in *Windows Settings → Personalization → Dynamic Lighting* |
| 🧪 | **ASUS ROG / TUF** | Gladius, Chakram, Keris, Harpe, Strix Impact, Pugio, Spatha X, TUF M3 / M5 mice · Azoth, Falchion, Strix Scope, Strix Flare, TUF K1-K7 keyboards · Balteus mats · Throne stands |
| 🧪 | **SteelSeries** | Aerox 3 / 5 / 9, Prime, Rival and Sensei mice · QcK Prism Cloth · Apex 3 / 5 / 7 / 9 / Pro keyboards |
| 🧪 | **Logitech G** | G403, G502, G703, G900, G903, G PRO Wireless mice · G213, G410, G512, G513, G810, G910, G PRO keyboards · G633, G635, G733, G933, G935 headsets · G560 · POWERPLAY |
| 🧪 | **NZXT** | HUE 2 · Smart Device V1 / V2 · RGB & Fan Controller · Kraken X2 / X3 / Z3 · N7 boards |
| 🧪 | **Lian Li** | Uni Hub SL / AL / SL-Infinity / SL V2 · Strimer L-Connect |
| 🧪 | **Cooler Master** | ARGB Controller · ARGB Gen 2 A1 / A1 Mini |
| 🧪 | **HyperX** | Pulsefire Dart |

GearBar sets lighting in the device's temporary memory where the device has one and never updates firmware. Exact
models are in [DEVICE-COVERAGE.md](DEVICE-COVERAGE.md#lighting).

Not supported: Corsair, MSI and ASRock lighting, ASUS Aura motherboards, RAM and graphics cards. Their protocols need
constant streaming, write to permanent memory, need a kernel driver or are not confirmed to be safe.

> [!TIP]
> Some models are implemented from public protocol documentation and still wait for a confirmation on real
> hardware. If your device works (or not), please open an issue with *Copy device report*: it helps a lot.

### Updates

GearBar looks for a new [release](https://github.com/vdgmstd/Gearbar/releases) shortly after it starts and then every
six hours (half an hour after a look that failed), without GitHub's API and its hourly limit. A new version is
announced in a notification; click it and confirm, and GearBar downloads the file over HTTPS, compares it with the
release's `SHA256.txt`, saves a copy of your settings and installs it, with its progress in the notification. Settings
are kept. The portable `GearBar.exe` replaces itself in its folder. Looking by itself can be switched off in
*Settings → System*, where *Check for updates...* looks at once.

Versions up to 1.4.7 do not update themselves: install the next one by hand once.

## Troubleshooting

| Problem | What to try |
|---|---|
| The device is not shown | Click **Refresh devices**. Make sure the receiver is plugged in and the device is on. Then try **Add wireless device**. |
| The level is shown as `–` | Some devices only report while they are awake: move the mouse or press a key. A few receivers answer only after a few seconds. |
| The widget disappeared | The taskbar may be full: GearBar shows its icons in the notification area until there is room. Move the widget to the other side of the tray in *Settings → Taskbar*. |
| Bluetooth headphones sound bad | Turn on *Settings → Bluetooth → Fix Bluetooth sound quality*. |
| A light changes back by itself | A vendor app (Synapse, Armoury Crate, G HUB...) paints over it. Turn off its lighting or close it, or leave the lights to it: *Settings → Lighting*. |
| A Razer light flashes green | Synapse shows its own effect each time the device wakes up. Set the same colour there as in GearBar, or close Synapse. |
| Vendor apps | GearBar runs next to G HUB, Synapse, SteelSeries GG and others, and reads G HUB and GG directly when they are running. Next to Synapse some Razer headsets answer only after a few seconds. |

## Privacy

GearBar does not collect telemetry and does not need an account. It connects to GitHub to look for updates and to
download them (switch it off in *Settings → System*), and to local vendor services on `127.0.0.1` (Logitech G HUB,
SteelSeries GG) when they are installed. Nothing about you or your devices is sent.

GearBar listens to the keyboard only while a light shows the scene *Key presses*. It uses which key it was to light that key
and keeps the time of its last press in memory; what you type is not stored, logged or sent.

---

## Building from source

<details>
<summary><b>Requirements, build, lint and release process</b></summary>

<br>

**Requirements**

- Rust **1.100+** (pinned in [`rust-toolchain.toml`](rust-toolchain.toml); `rustup` installs it automatically)
- Windows 10/11 with the MSVC build tools, **or** Linux / WSL with [`cargo-xwin`](https://github.com/rust-cross/cargo-xwin)
  and `llvm-rc` on `PATH`
- [Inno Setup 6](https://jrsoftware.org/isinfo.php) for the installer (optional)

**Build on Windows**

```powershell
git clone https://github.com/vdgmstd/Gearbar.git
cd Gearbar
cargo build --release            # target\release\GearBar.exe
cargo test --release
& "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe" installer.iss   # target\release\GearBar-Setup.exe
```

**Cross-compile from Linux / WSL**

```bash
cargo install cargo-xwin
export PATH=/usr/lib/llvm-21/bin:$PATH   # provides llvm-rc for the icon and manifest
cargo xwin build --release --target x86_64-pc-windows-msvc
```

**Lint**

```bash
cargo fmt --all --check
cargo clippy --release --all-targets -- -D warnings
```

Lint levels live in `[lints]` in [`Cargo.toml`](Cargo.toml), formatting rules in [`rustfmt.toml`](rustfmt.toml).

**Branches and releases**

The project follows git flow: `master` holds released code, `develop` collects the next version, work happens in
`feature/*`, `release/*` and `hotfix/*` branches. Commits follow [Conventional Commits](https://www.conventionalcommits.org)
(`feat(drivers): add Razer Viper V3 Pro`, `fix(flyout): …`).

To release, bump the version in `Cargo.toml` and `VERSION`, add a section to [`CHANGELOG.md`](CHANGELOG.md), merge into
`master` and push a `vX.Y.Z` tag. The [release workflow](.github/workflows/release.yml) tests, builds the executable
and the installer, writes `SHA256.txt` and publishes the GitHub release with the changelog section as its description.

</details>

## License

GearBar is © 2026 [coldestheart](https://github.com/coldestheart) and is released under the
[GNU General Public License v3.0 or later](LICENSE).

You may use, study, modify and share it, including in your own projects, as long as derived work stays under the
GPL and keeps the copyright notice with a credit to the original author and this repository. See [NOTICE](NOTICE) for
the protocol references GearBar is built on.

Product names and trademarks belong to their owners and are only used to identify compatible hardware.
