# Installation

Sailhand runs on the printer host, starts fullscreen at boot and is updated by Moonraker. Check the
[requirements](hardware.md) first. Other ways: [Debian and Arch packages](packages.md), [Android](android.md),
[Linux and Windows desktop](desktop.md).

## On the printer host

Is KlipperScreen installed? [Switch it off or remove it](#if-klipperscreen-is-installed) first.

Run as the user that runs Klipper and Moonraker:

```bash
curl -fsSLO https://github.com/freakydude/sailhand/releases/latest/download/get-sailhand.sh
bash get-sailhand.sh -m http://127.0.0.1:7125
```

The script downloads the zip for the architecture of the host and runs its `install.sh` with the given options. The
installer checks glibc, architecture and packages first and stops with a message if something does not fit.

| Option                    | Meaning                                                                   |
| ------------------------- | ------------------------------------------------------------------------- |
| `-m <url>`                | Moonraker address                                                         |
| `-d <folder>`             | `printer_data` folder. The default is `~/printer_data`.                   |
| `-c stable\|beta`         | [Update channel](#updates-and-channels). The default is `stable`.         |
| `-r 0\|90\|180\|270`      | [Turn the display](display.md#turning-the-display) clockwise.                       |

Run again, the installer keeps the Moonraker address and the `printer_data` folder of the existing installation
unless they are given. In a terminal it asks for the rotation, Enter keeps the current one.

After changing the display, run the installer again.

<details>
<summary>What the installer does, and where the files are</summary>

The installer:

- installs the packages listed in `system-dependencies.json`, among them the kiosk compositor `cage`;
- copies the program to `~/sailhand`;
- creates the systemd service `sailhand`: fullscreen on `tty1` through `cage`, or the
  [framebuffer fallback](display.md#spi-displays-framebuffer-fallback) on a system without a DRM/KMS device;
- installs the udev rule `70-sailhand-backlight.rules` for [brightness and standby](display.md#brightness-and-standby)
  and the polkit rule `50-sailhand.rules` for the [network settings](connection.md#wi-fi-and-ethernet), and adds the
  user to the groups `video`, `input`, `render`, `i2c` and `netdev`;
- adds `[update_manager sailhand]` to `moonraker.conf` and `sailhand` to `moonraker.asvc`, then restarts Moonraker.

Files of an installation:

| Path                                      | Content                                                          |
| ----------------------------------------- | ---------------------------------------------------------------- |
| `~/sailhand`                              | The program. Moonraker replaces this folder on an update.        |
| `printer_data/config/sailhand.conf`       | [Settings](configuration.md#settings-file)                       |
| `printer_data/logs/sailhand.log`          | [Log](bug-reports.md#log)                                      |
| `~/.config/sailhand/credentials.json`     | [Moonraker login](connection.md#moonraker-login) and trusted certificates |
| `~/.cache/sailhand/pictures`              | Print pictures already drawn, at most [50 MB](configuration.md#sailhand). May be deleted at any time. |

</details>

## If KlipperScreen is installed

Only one program can use the display. Switch KlipperScreen off or remove it before you install Sailhand.

**Switch it off** to try Sailhand and keep the way back:

```bash
sudo systemctl disable --now KlipperScreen
```

Leave KlipperScreen out of updates while it is off: Moonraker restarts it after an update, and it takes the display
again. If that happened, run the command once more.

To go back to KlipperScreen:

```bash
sudo systemctl disable --now sailhand
sudo systemctl enable --now KlipperScreen
```

**Remove it** if you no longer need it. KlipperScreen has no uninstall script of its own, but
[KIAUH](https://github.com/dw-0/kiauh) can remove it: **Remove**, then **KlipperScreen**. This deletes the service,
`~/KlipperScreen` with any changes of your own, and the entry in Moonraker's update manager.

## Release or pre-release

The [releases page](https://github.com/freakydude/sailhand/releases) offers two builds:

| Build       | Content                                                         | Update channel |
| ----------- | --------------------------------------------------------------- | -------------- |
| Release     | A tagged state of `main` (`vX.Y.0`). Few updates.               | `stable`       |
| Pre-release | The latest `main` (`vX.Y.Z`), one for every merged app change.  | `beta`         |

Every open pull request is built as well, to try a change before it is merged. A comment on the pull request links the
packages; downloading them needs a GitHub login. Install such a zip [by hand](#installing-from-the-zip). The next
update replaces it.

## Updates and channels

Sailhand appears in the update list of Mainsail, Fluidd and its own System page. Moonraker downloads the zip of the
new version, replaces `~/sailhand` and restarts the service. The installer writes this section to `moonraker.conf`;
add it by hand if `moonraker.conf` lives elsewhere:

```ini
[update_manager sailhand]
type: zip
channel: stable
repo: freakydude/sailhand
path: ~/sailhand
managed_services: sailhand
system_dependencies: system-dependencies.json
```

| Channel  | Updates                                                         |
| -------- | --------------------------------------------------------------- |
| `stable` | Releases `vX.Y.0` only                                          |
| `beta`   | Releases and the pre-release of every change on `main`          |

To change the channel, edit `channel:` and restart Moonraker:

```bash
sudo systemctl restart moonraker
```

The installer writes the section only once; `-c beta` does not change an existing `channel:` line.

An update replaces only the program folder. When a version needs more outside of it (service options, udev or polkit
rules, groups), System → Updates says so. Then run the installer once; it keeps address, folder and settings:

```bash
~/sailhand/install.sh
```

The Debian package brings everything along with each version.

## Installing from the zip

Download `sailhand-<target>.zip` for the architecture from the
[releases](https://github.com/freakydude/sailhand/releases), then:

```bash
unzip sailhand-aarch64-unknown-linux-gnu.zip -d sailhand-setup
cd sailhand-setup && ./install.sh -m http://127.0.0.1:7125
```

The options are the same as above. The folder `sailhand-setup` can be deleted afterwards.

## Uninstall

Installed with the installer (add `-d <folder>` if `printer_data` is not `~/printer_data`):

```bash
~/sailhand/uninstall.sh
```

The script removes the service, the udev and polkit rules, `~/sailhand`, the kept print pictures, the section
`[update_manager sailhand]` and the entry in `moonraker.asvc`, restarts Moonraker and gives `tty1` back to the login
console. It keeps the system packages (`cage`, `seatd`, …), `sailhand.conf`, the log and
`~/.config/sailhand/credentials.json`.

Installed as package, see [Debian package](packages.md#debian-and-ubuntu) or [Arch Linux package](packages.md#arch-linux).
