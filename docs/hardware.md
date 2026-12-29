# Requirements

Sailhand reads what Klipper and its plugins report through Moonraker. So any machine driven by a supported plugin is
covered, whatever its name.

## What you need

| What          | Needed                                                                                          |
| ------------- | ----------------------------------------------------------------------------------------------- |
| Printer       | [Klipper](https://www.klipper3d.org/) with [Moonraker](https://moonraker.readthedocs.io/), e.g. set up by KIAUH or MainsailOS |
| Host system   | Debian 12 or newer, Raspberry Pi OS Bookworm or newer, Ubuntu 22.04 or newer, Armbian on these; glibc 2.35 or newer, `cage` and `seatd`. See [Installation](install.md#on-the-printer-host). |
| Host hardware | Raspberry Pi, BTT CB1/CB2 and similar boards: `aarch64`, `armv7` or `x86_64`                     |
| Display       | Any display the host drives (HDMI, DSI); best 5" or more at 800x480. Framebuffer-only displays (SPI) through the [fallback](display.md#spi-displays-framebuffer-fallback). |
| Input         | A touch screen; mouse and keyboard work as well                                                 |
| Optional      | NetworkManager for Wi-Fi, a controllable backlight for brightness and standby, the plugins below |

Sailhand also runs as a window on [Linux and Windows](desktop.md) and as an app on
[Android](android.md), and connects to a Moonraker on the network.

## Operating system

One build per architecture runs on every system with glibc 2.35 or newer and the packages `cage` and `seatd`:

| System                                    | Status                                                 |
| ----------------------------------------- | ------------------------------------------------------ |
| Debian 12 Bookworm, 13 Trixie             | supported                                              |
| Raspberry Pi OS Bookworm or newer         | supported (32-bit and 64-bit)                          |
| Ubuntu 22.04, 24.04 and Armbian on them   | supported; `cage` and `seatd` come from `universe`     |
| Armbian Bookworm or Trixie                | supported                                              |
| Debian 11 Bullseye and images based on it | not supported: no `cage` and no `seatd`                |

## Plugins

Every plugin is optional and detected automatically.

| Plugin | What Sailhand does with it | Typical hardware |
| ------ | -------------------------- | ---------------- |
| [Happy Hare](https://github.com/moggieuk/Happy-Hare), current v4 | Gates, filament path, buffer, FlowGuard, flow rate; select, load, eject; tool-to-gate map, EndlessSpool, service; several units | ERCF, Tradrack, Box Turtle, Night Owl, QuattroBox, BTT ViViD, HTLF, EMU, Angry Beaver, 3MS, 3D Chameleon, Pico MMU, MMX, KMS, QIDI Box, custom designs |
| [AFC](https://github.com/AFCProject/AFC-Klipper-Add-On) | Lanes, lane in use, tool map, service; AFC's own tool changer | Box Turtle, Night Owl, QuattroBox, HTLF, EMU, ViViD, Claymore, OpenAMS; Snapmaker U1 through `AFC_Toolchanger` |
| [klipper-toolchanger](https://github.com/viesturz/klipper-toolchanger), [klipper-toolchanger-easy](https://github.com/jwellman80/klipper-toolchanger-easy) | Heads with nozzle, spool and state; select, pick up, drop; initialize and recover; also with Happy Hare or AFC | [StealthChanger](https://github.com/DraftShift/StealthChanger), [TapChanger](https://github.com/viesturz/tapchanger) |
| [Spoolman](https://github.com/Donkie/Spoolman) (Moonraker's `spoolman` component) | Spool in use, spool per gate or head, spool picker with weighing, preset, hints before a print | any spools |
| [klipper-led_effect](https://github.com/julianschill/klipper-led_effect) | Effects on and off | Neopixel, WS2812, SK6812 |
| Moonraker's `wled` and `power` components | WLED strips and power devices on and off | WLED controllers, smart plugs, relays |

Without a plugin Sailhand follows these conventions (see [Slicer and macros](macros.md)):

- the layer pause of [mainsail-config](https://github.com/mainsail-crew/mainsail-config);
- `LOAD_FILAMENT` and `UNLOAD_FILAMENT`;
- tool macros `T0` … `Tn` with the variables `spool_id` and `active`, as Fluidd and Mainsail use them, for several
  extruders, IDEX or a nozzle changer built from macros.

Klipper's `[extruder1]` and `[dual_carriage]` need no plugin; Sailhand shows the heater of every extruder.

## Not supported yet

- Languages other than English.
- IDEX modes (copy, mirror) and the assignment of heads to carriages.
- KTC by TypQxQ (`ktc` objects); tool macros `T<n>` still work.
- Kalico has not been tried.
- A Windows installer; on Windows Sailhand runs from the unpacked zip.
- Own layouts for 7" and 4.3" displays; until then the 800x480 layout is scaled.

Missing something? Open a [hardware support issue](https://github.com/freakydude/sailhand/issues/new/choose) with
the [diagnostic report](bug-reports.md).

## Privacy

Sailhand talks to the chosen printer's Moonraker, on System → Printers also to the saved printers and those announced
on the local network, and on the printer host to NetworkManager. Spoolman, power devices and WLED are reached through
Moonraker. It asks GitHub for the release text of a web client or zip update when you open that entry and, on Android
and Windows, once a day for a newer release (`update_channel: off` turns this off). There is no telemetry. Updates are
downloaded by Moonraker from the GitHub releases. Log and diagnostic report stay on the printer until you share them;
see [Log](bug-reports.md#log) and [Bug reports](bug-reports.md).
