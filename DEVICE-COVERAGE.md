# Device coverage

GearBar's device readers come in two sets: core models with a compatibility reader, and additional families (each driver names its protocol sources; see [NOTICE](NOTICE)). When a listed core USB device has no fresh native reading, the compatibility reader uses its known protocol. It also reads Logitech G HUB when the local service is running. Hardware confirmation is tracked per connection.

## Core models

| Device | GearBar coverage |
|---|---|
| 8BitDo Ultimate 2 Wireless for PC | Ported the existing `2DC8:310B` receiver reader and packet test. |
| ASUS ROG Harpe Ace Aim Lab Edition | Imported ROG Omni and direct USB readers. |
| ATK X1 SE | The imported CompX reader covers the `373B:10C9` receiver. Exact X1 SE identification needs hardware confirmation. |
| AULA F75 Max | Ported the existing `05AC:024F` / `FF60:0061` receiver reader. Charging-state validation is pending. |
| Hollyland LARK A2 | Status read (command `10`) on the `3547:0411` USB-C receiver's FF90 collection: level and charging of both transmitters. Live 93 % reading on hardware. Mute is the receiver's Windows microphone. |
| HyperX Cloud Alpha Wireless | Imported legacy reader matches `03F0:098D`. |
| HyperX Cloud Alpha 2 Wireless | Ported the existing `03F0:08BE` base station reader and packet test. |
| HyperX Cloud III Wireless | Imported `05B7` / `0C9D` receiver reader. The compatibility reader covers the existing `06B7` USB path. |
| Logitech G305 LIGHTSPEED | Generic HID++ receiver support with a dedicated `046D:C53F` reader as fallback. |
| Logitech G535 LIGHTSPEED | Native HID++ ADC support for `046D:0AC4`, including its model-specific voltage curve and charging/full power states. |
| Logitech G735 LIGHTSPEED | Imported dedicated HID++ receiver reader. |
| Logitech G930 | Pre-HID++ feature-report reader for the `046D:0A1F` receiver. Needs hardware confirmation. |
| Logitech PRO X Wireless | Imported HID++ reader includes its voltage calibration. The compatibility reader preserves the G HUB path. |
| Logitech PRO X2 SUPERSTRIKE | Generic HID++ Unified Battery reader is available. Verify the `C54D` receiver and model name. |
| Logitech G435 (`046D:0ACB` / `0ADF`) | Native reader: older Realtek dongle uses FFC0 feature/report-6 bridge (audio-gated); newer Holtek uses FF00 CRC frames. Shown as **G435 Wireless Gaming Headset**. |
| Keychron Link (`3434:D030` / `D031`) | Mice via 008C feature report 51. Keyboards via FF60 B2/A4 — stock firmware does **not** answer A4 over 2.4 GHz (listen-only stays empty); needs Bluetooth or patched A4-push firmware. Guided Launcher capture still wanted if stock ever exposes %. |
| MageGee Light87 / Yunzii B87 | Reads the shared `056D:C077` 2.4 GHz receiver; `28E9:307E` is the keyboard on its cable. Needs hardware confirmation on MageGee. |
| Razer BlackShark V3 Pro | Reads the `1532:0577` PC receiver, with packet tests. |
| Razer Kraken V4 | FF14 frames through the `1532:056C` receiver (level `21`, charging `2A`) or the `056B` cable. Live 15% reading on the receiver matched Synapse; next to Synapse the headset answers after ~3 s. |
| Razer Kraken V4 Pro | Same reader for the `0568` control hub and `0567` cable, from the RGBLizard protocol notes. Needs hardware confirmation. |
| Razer Nari | Feature-report status read through the `1532:051C` dongle. Needs hardware confirmation. |
| Sony DualShock 4, DualSense, DualSense Edge | Imported PlayStation readers. Basic Bluetooth reports can omit battery information. |
| SteelSeries Apex Pro TKL Wireless | Ported the existing SteelSeries GG reader. It reads the installed GG service over loopback. |
| Turtle Beach Atlas Air | Vendor-collection status read through the `10F5:225E` transmitter. Needs hardware confirmation. |
| VXE R1 / NordicMouse | Supports the `3554:F58A` and `373B:1272` receivers and the `3554:F58C` and `373B:1273` cable interfaces. The `373B:1273` cable returned a live 100% reading on hardware. |

## Additional families

Examples worth testing first are SteelSeries Arctis Nova and GameBuds, Corsair Virtuoso and HS80 MAX, Redragon M913 and M915, Endgame Gear OP1w and XM2w, Sony INZONE H5 and PULSE 3D, Audeze Maxwell, and Apple AirPods. The family index specifies receiver variants, firmware conditions, and coarse readings. The BlackShark V2 Pro PlayStation driver is inactive in this preview because its read temporarily changes dongle mode.
