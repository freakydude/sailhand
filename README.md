<img src="assets/logo/sailhand.svg" alt="Sailhand logo" width="96" align="right">

# Sailhand

**A touch screen for Klipper, with Happy Hare, AFC, tool changers and Spoolman built in.**

Sailhand is a native app for the display of a 3D printer. It runs on the printer host (Raspberry Pi, BTT CB1/CB2 and
similar), starts fullscreen at boot and talks to [Klipper](https://www.klipper3d.org/) through
[Moonraker](https://moonraker.readthedocs.io/). It is written in Rust with [Slint](https://slint.dev/) and needs no
browser and no desktop.

Formerly FreakyMate; an installed FreakyMate does not update to Sailhand, see
[Coming from FreakyMate](docs/install.md#coming-from-freakymate).

![Print page with Happy Hare and Spoolman](docs/screenshots/print.png)

## Features

- **Printing:** files with thumbnails, start, pause, cancel, exclude objects, pause at a layer.
- **Machine:** jog, move to a position or with joystick pads, home, level; bed calibration, PID tuning, macros;
  heaters, fans, light, console, updates and Wi-Fi.
- **Multi-material and tool changers:** [Happy Hare](https://github.com/moggieuk/Happy-Hare) 4.1 or newer,
  [AFC](https://github.com/AFCProject/AFC-Klipper-Add-On),
  [klipper-toolchanger](https://github.com/viesturz/klipper-toolchanger) and
  [klipper-toolchanger-easy](https://github.com/jwellman80/klipper-toolchanger-easy), also combined, on one Changer page.
- **[Spoolman](https://github.com/Donkie/Spoolman):** spool in use, spool picker with weighing, hints when file and
  filament differ.
- Shows only what the printer has. Updates through Moonraker's update manager. No cloud, no telemetry.

|                                               |                                                               |                                                    |
| --------------------------------------------- | ------------------------------------------------------------- | -------------------------------------------------- |
| ![Files](docs/screenshots/files.png)          | ![Motion](docs/screenshots/move.png)                          | ![Thermal](docs/screenshots/temperature.png)       |
| ![Happy Hare gates](docs/screenshots/mmu.png) | ![Tool changer heads](docs/screenshots/toolchanger-heads.png) | ![Spool picker](docs/screenshots/spool-picker.png) |

> [!IMPORTANT]
> **Young software, tested on a few printers:** a modified Artillery Sidewinder and two Voron 2.4, one with Happy
> Hare and one with an ERCF ([Tested setups](docs/hardware.md#tested-setups)). Tool changers, AFC and several Happy
> Hare units were built from the source code of these projects and tried against a simulated printer. I am fairly
> confident that it works on your printer too; if not, please [tell me](#contact).
> Sailhand moves motors, heats and restarts services: do not leave the printer unattended while trying it. It comes
> without warranty or liability, as far as the law allows (sections 15 and 16 of the [GPL](LICENSE)).

## Installation

Requires Klipper and Moonraker on Debian 12, Raspberry Pi OS Bookworm or Ubuntu 22.04 (or newer) and a display,
ideally 5" at 800x480 with touch. Run on the printer host, as the user that runs Klipper and Moonraker:

```bash
curl -fsSLO https://github.com/freakydude/sailhand/releases/latest/download/get-sailhand.sh
bash get-sailhand.sh -m http://127.0.0.1:7125
```

Sailhand then starts on the display at every boot, and new versions appear in the update list of Mainsail, Fluidd and
its own System page. Packages, Android, desktop and update channels: see [Installation](docs/install.md).

## Documentation

See the [documentation overview](docs/README.md).

## Contact

Questions, ideas or a printer to show: join the Discord. Bugs and feature requests:
[GitHub issues](https://github.com/freakydude/sailhand/issues/new/choose). Pull requests: see
[Contributing](CONTRIBUTING.md).

<a href="https://discord.gg/Ja2cxCcmJQ"><img src="https://img.shields.io/badge/Discord-join%20the%20chat-5865F2?style=for-the-badge&logo=discord&logoColor=white" alt="Join the Discord" height="40"></a>

Sailhand is a spare-time project, so answers may take a while. If you want to say thanks:

<a href="https://ko-fi.com/freakydude"><img src="https://ko-fi.com/img/githubbutton_sm.svg" alt="Support me on Ko-fi" height="40"></a>
<a href="https://www.patreon.com/freakydude"><img src="https://c5.patreon.com/external/logo/become_a_patron_button.png" alt="Become a patron" height="40"></a>
<a href="https://www.buymeacoffee.com/freakydude"><img src="https://cdn.buymeacoffee.com/buttons/v2/default-yellow.png" alt="Buy me a coffee" height="40"></a>

## Made possible by

Sailhand only shows and controls what other projects do. Thank you to:

- [Klipper](https://github.com/Klipper3d/klipper) and [Moonraker](https://github.com/Arksine/moonraker), including
  Moonraker's update manager.
- [Happy Hare](https://github.com/moggieuk/Happy-Hare), [AFC](https://github.com/AFCProject/AFC-Klipper-Add-On),
  [klipper-toolchanger](https://github.com/viesturz/klipper-toolchanger),
  [klipper-toolchanger-easy](https://github.com/jwellman80/klipper-toolchanger-easy),
  [klipper-led_effect](https://github.com/julianschill/klipper-led_effect) and
  [Spoolman](https://github.com/Donkie/Spoolman).
- [Mainsail](https://github.com/mainsail-crew/mainsail) and [Fluidd](https://github.com/fluidd-core/fluidd), whose
  macro conventions Sailhand follows, and [KlipperScreen](https://github.com/KlipperScreen/KlipperScreen) with the
  [KlipperScreen Happy Hare Edition](https://github.com/moggieuk/KlipperScreen-Happy-Hare-Edition) for their work on
  Klipper touch screens.
- [cage](https://github.com/cage-kiosk/cage), the Wayland kiosk, and NetworkManager.
- [Slint](https://slint.dev/) and the Rust crates Sailhand is built with, among them [Tokio](https://tokio.rs/),
  [reqwest](https://github.com/seanmonstar/reqwest), [tokio-tungstenite](https://github.com/snapview/tokio-tungstenite),
  [serde](https://serde.rs/), [image](https://github.com/image-rs/image), [zbus](https://github.com/dbus2/zbus) and
  [clap](https://github.com/clap-rs/clap).
- [#3DBenchy](https://www.3dbenchy.com/) (CC0) for the boat in the screenshots.

## License

GPL-3.0-or-later, see [LICENSE](LICENSE). Slint is used under its GPLv3 option. The packages list the licenses of all
dependencies in `THIRD-PARTY-LICENSES.html`.

- **Use is free for everyone**, companies included, e.g. on your own printers or in a print farm.
- **Building Sailhand into a product** (preinstalled on printers, displays or kits) is possible under the GPL. For
  other terms, see [COMMERCIAL.md](COMMERCIAL.md).
- **Name and logo** are not covered by the GPL; forks and products need their own name, see
  [TRADEMARKS.md](TRADEMARKS.md).
