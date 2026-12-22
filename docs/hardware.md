# Requirements and hardware

This document lists what Sailhand needs and which Klipper plugins it supports. Sailhand reads the state that Klipper
and its plugins report through Moonraker, so any machine driven by a supported plugin is covered, whatever its name.

## Requirements

| What          | Needed                                                                                          |
| ------------- | ----------------------------------------------------------------------------------------------- |
| Printer       | [Klipper](https://www.klipper3d.org/) with [Moonraker](https://moonraker.readthedocs.io/), e.g. set up by KIAUH or MainsailOS |
| Host system   | Debian 12 or newer, Raspberry Pi OS Bookworm or newer, Ubuntu 22.04 or newer, Armbian on these; glibc 2.35 or newer, `cage` and `seatd`. See [Installation](install.md#installing-on-the-printer-host). |
| Host hardware | Raspberry Pi, BTT CB1/CB2 and similar boards: `aarch64`, `armv7` or `x86_64`                     |
| Display       | Any display the host drives (HDMI, DSI); best 5" or more at 800x480. Framebuffer-only displays (SPI) through the [fallback](install.md#framebuffer-fallback). |
| Input         | A touch screen; mouse and keyboard work as well                                                 |
| Optional      | NetworkManager for Wi-Fi, a controllable backlight for brightness and standby, the plugins below |

Sailhand also runs as a window on [Linux and Windows](install.md#desktop-linux-windows) and as an app on
[Android](install.md#android), and connects to a Moonraker on the network.

## Plugins

Every plugin is optional and detected automatically.

| Plugin | What Sailhand does with it | Typical hardware | Tested on |
| ------ | -------------------------- | ---------------- | --------- |
| [Happy Hare](https://github.com/moggieuk/Happy-Hare), current v4 | Gates, filament path, buffer, FlowGuard, flow rate; select, load, eject; tool-to-gate map, EndlessSpool, service; several units | ERCF, Tradrack, Box Turtle, Night Owl, QuattroBox, BTT ViViD, HTLF, EMU, Angry Beaver, 3MS, 3D Chameleon, Pico MMU, MMX, KMS, QIDI Box, custom designs | real printers with one unit; several units against the simulator |
| [AFC](https://github.com/AFCProject/AFC-Klipper-Add-On) | Lanes, lane in use, tool map, service; AFC's own tool changer | Box Turtle, Night Owl, QuattroBox, HTLF, EMU, ViViD, Claymore, OpenAMS; Snapmaker U1 through `AFC_Toolchanger` | simulator |
| [klipper-toolchanger](https://github.com/viesturz/klipper-toolchanger), [klipper-toolchanger-easy](https://github.com/jwellman80/klipper-toolchanger-easy) | Heads with nozzle, spool and state; select, pick up, drop; initialize and recover; also with Happy Hare or AFC | [StealthChanger](https://github.com/DraftShift/StealthChanger), [TapChanger](https://github.com/viesturz/tapchanger) | simulator |
| [Spoolman](https://github.com/Donkie/Spoolman) (Moonraker's `spoolman` component) | Spool in use, spool per gate or head, spool picker with weighing, preset, hints before a print | any spools | real printers |
| [klipper-led_effect](https://github.com/julianschill/klipper-led_effect) | Effects on and off | Neopixel, WS2812, SK6812 | real printer |
| Moonraker's `wled` and `power` components | WLED strips and power devices on and off | WLED controllers, smart plugs, relays | real printers |

The simulated printer used for testing (see [Development](development.md#try-it-without-a-printer)) follows the
source code of Happy Hare and AFC at the versions named in [multi-tool.md](multi-tool.md#what-each-source-reports).

Without a plugin Sailhand follows these conventions (see [Slicer and macros](printer-setup.md)):

- the layer pause of [mainsail-config](https://github.com/mainsail-crew/mainsail-config);
- `LOAD_FILAMENT` and `UNLOAD_FILAMENT`;
- tool macros `T0` … `Tn` with the variables `spool_id` and `active`, as Fluidd and Mainsail use them, for several
  extruders, IDEX or a nozzle changer built from macros.

Klipper's `[extruder1]` and `[dual_carriage]` need no plugin; Sailhand shows the heater of every extruder.

## Tested setups

| Printer                         | Plugins                                                                         |
| ------------------------------- | ------------------------------------------------------------------------------- |
| Voron 2.4 R2                    | Happy Hare (custom type-B unit, one gate), Spoolman, led_effect, a power device |
| Artillery Sidewinder (modified) | Spoolman, a power device                                                        |
| Voron 2.4 R2                    | Happy Hare with an ERCF of 8 gates, WLED                                        |

| Display                          | Size and connection                                    |
| -------------------------------- | ------------------------------------------------------ |
| BTT HDMI5                        | 5", 800x480, HDMI                                      |
| Raspberry Pi Touch Display v1    | 7", 800x480, DSI                                       |
| TFT35                            | 3.5", SPI, framebuffer fallback (on the Sidewinder)    |

Everything else was tried against the simulated printer only.

## Not supported yet

- Languages other than English.
- IDEX modes (copy, mirror) and the assignment of heads to carriages.
- KTC by TypQxQ (`ktc` objects); tool macros `T<n>` still work.
- Kalico has not been tried.
- A Windows installer; on Windows Sailhand runs from the unpacked zip.
- Own layouts for 7" and 4.3" displays; until then the 800x480 layout is scaled.

Missing something? Open a [hardware support issue](https://github.com/freakydude/sailhand/issues/new/choose) with
the [diagnostic report](configuration.md#bug-reports).

## Privacy

Sailhand talks to the chosen printer's Moonraker, on System → Printers also to the saved printers and those announced
on the local network, and on the printer host to NetworkManager. Spoolman, power devices and WLED are reached through
Moonraker. It asks GitHub for the release text of a web client or zip update when you open that entry and, on Android
and Windows, once a day for a newer release (`update_channel: off` turns this off). There is no telemetry. Updates are
downloaded by Moonraker from the GitHub releases. Log and diagnostic report stay on the printer until you share them;
see [Log](configuration.md#log) and [Bug reports](configuration.md#bug-reports).
