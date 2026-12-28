# Configuration

This document describes the command line, the settings file and the settings that are not made on the screen. Most
settings are changed on System → Settings.

## Command line

```text
sailhand [OPTIONS]
```

| Option                 | Meaning                                                                                       |
| ---------------------- | --------------------------------------------------------------------------------------------- |
| `-m, --moonraker <url>` | Moonraker address used until a printer is chosen on System → Printers. The default is `http://127.0.0.1:7125`. |
| `-f, --fullscreen`     | Kiosk mode for a touch screen: fullscreen, no window frame, no mouse pointer. The services start Sailhand with it. |
| `--framebuffer`        | Draw to `/dev/fbN` without `cage` (Linux); implies `--fullscreen`. See [Framebuffer fallback](install.md#framebuffer-fallback). |
| `--settings <file>`    | Settings file. The default is `~/.config/sailhand/settings.conf` (Windows: `%APPDATA%\sailhand\settings.conf`); the installer passes `printer_data/config/sailhand.conf`. |
| `-l, --logfile <file>` | Log file, rotated daily. Without it the log goes to stderr only; the installer passes `printer_data/logs/sailhand.log`. |
| `--report [<file>]`    | Write a [diagnostic report](#bug-reports) and exit.                                           |
| `--simulate-network`   | Simulated Wi-Fi and Ethernet (development builds only).                                       |
| `--simulate-backlight` | Simulated backlight (development builds only).                                                |

Environment variables:

| Variable                         | Effect                                                                   |
| -------------------------------- | ------------------------------------------------------------------------ |
| `RUST_LOG=debug`                 | Log level; takes precedence over `verbose_log`                           |
| `SLINT_BACKEND=winit-software`   | Software rendering, for trouble with the GPU driver                      |
| `SLINT_SCALE_FACTOR=1.5`         | Fixed scale; turns off fitting the layout to the display                 |

## Settings file

The settings file uses the INI format of `printer.cfg` and `moonraker.conf`, so Mainsail and Fluidd edit it like the
other configs. It is `printer_data/config/sailhand.conf` with the installer or a package, else
`~/.config/sailhand/settings.conf`. Test builds (version suffix `-dev` or `-pr.…`) use the folder `sailhand-dev`
instead. Sailhand creates the file at the first start.

Format:

- Sections are `[kind]` or `[kind name]`, options `key: value` (`=` is read too). Keys are not case-sensitive.
- Comments start with `#` or `;`. After a value they need a space before them.
- Lists are comma-separated or one entry per indented line.
- Booleans are `True` and `False` (`yes`/`no`, `on`/`off`, `1`/`0` are read too).

As in `printer.cfg`, the block below the `SAVE_CONFIG` line is written by Sailhand; do not edit it. An example:

```ini
[sailhand]
fullscreen: True
keep_screen_on: False
hide_temperature_reports: True
verbose_log: False

[printer voron]
moonraker: http://voron.local:7125
hidden_macros:
    LOAD_FILAMENT
    UNLOAD_FILAMENT

[printer ratrig]
moonraker: http://ratrig.local:7125

[printer workshop]
moonraker: https://192.168.1.20:7130

[preset PLA]
extruder: 210
bed: 60

[preset PETG]
extruder: 240
bed: 80

[step_choices]
move_mm: 0.1, 1, 10, 50, 100

[backlight]
brightness: 80
off_when_idle_minutes: 5

#*# <---------------------- SAVE_CONFIG ---------------------->
#*# DO NOT EDIT THIS BLOCK OR BELOW. The contents are auto-generated.
#*#
#*# [sailhand]
#*# printer = voron
#*#
#*# [selected_steps]
#*# move_mm = 1
#*# z_offset_mm = 0.025
#*# temperature = 5
#*# extrude_mm = 10
#*# extrude_speed = 5
#*# drive_speed = 50
#*#
#*# [printer voron]
#*# uuid = 0123456789abcdef0123456789abcdef
#*# known_macros = PARK, LOAD_FILAMENT, UNLOAD_FILAMENT
#*#
#*# [printer ratrig]
#*# known_macros = PARK
#*#
#*# [setup voron]
#*# heaters.tune.heater_generic_chamber = at=1765106700; section=heater_generic chamber; target=heater_generic chamber; pid_Kp=21.034; pid_Ki=1.102; pid_Kd=100.389
#*# z_height.paper_test = at=1765106580; section=probe; z_offset=0.550
```

Restart Sailhand after editing the file:

```bash
sudo systemctl restart sailhand          # installer
sudo systemctl restart sailhand@$USER    # package
```

Mainsail and Fluidd can restart it too, since the installer adds it to `moonraker.asvc`.

How Sailhand treats the file:

- It writes only the values changed on the screen. Comments, blank lines and edits made by hand stay.
- A commented-out option means its default. A commented-out `[printer …]` or `[preset …]` section is not used.
- If the file cannot be read (a bad value such as `fullscreen: tru`, a duplicate section or option, a `[printer]`
  without `moonraker`), Sailhand starts with the defaults, does not overwrite the file and logs the line. Unknown
  sections and options are logged and ignored.
- A file in the old TOML format is renamed to `<name>.old` and replaced by the defaults.
- Below the `SAVE_CONFIG` line every line starts with `#*#`. It holds the printer in use, the step sizes chosen last
  and, per printer, its `uuid`, `known_macros` and the last setup results (`[setup …]`, one line per step and heater; a line
  Sailhand cannot read stays as it is). A line there without `#*#` is an error. Renaming a `[printer …]`
  section is harmless.

### [sailhand]

General settings.

```ini
[sailhand]
#fullscreen: False
#   Fill the screen in a window on a desktop. The kiosk mode (-f) is
#   always fullscreen.
#keep_screen_on: True
#   Keep the screen on while Sailhand runs (Android only).
#accent: cyan
#   Accent colour of the screen: red, orange, yellow, green, cyan,
#   blue or magenta, or a hue from 0 to 359 (degrees on the colour
#   wheel). Settings → Colours offers the same.
#hide_temperature_reports: True
#   Hide the temperature reports Klipper sends while waiting for a
#   heater from the console.
#live_print_picture: True
#   Draw the picture of the print page from the G-code (Settings →
#   Display). Off: the file is not downloaded and the slicer's
#   thumbnail shows.
#print_picture_cache_mb: 50
#   Space in MB for the pictures already drawn, so that a file shows
#   its picture at once the next time; enough for some 200 files.
#   The longest unused ones go first. 0 keeps none.
#verbose_log: False
#   Write the verbose log, see "Log" below.
#rotation: 0
#   Turn picture and touch clockwise by 0, 90, 180 or 270 degrees.
#   Read at every start; restart Sailhand after a change. The
#   installer can set it too (-r).
#update_channel:
#   stable, beta or off: which releases Sailhand looks for on GitHub
#   (Settings → About). Only on Android, Windows and in a build of
#   your own, not in an installation by the installer or a package;
#   the first start writes the channel of the installed build.
```

### [printer]

A saved printer (System → Printers). One section per printer; the name may be changed.

```ini
[printer my_printer]
moonraker:
#   Moonraker address, e.g. http://voron.local:7125 or
#   https://192.168.1.20:7130. This parameter must be provided.
#hidden_macros:
#   Macros hidden from Actions → Macros (Settings → Macros).
#light:
#   The light of the quick switch, e.g. "neopixel chamber" or
#   "wled enclosure". Without the option, Sailhand looks for one by
#   name at the first connection and writes the result, also an empty
#   value for none. From then on only the option counts
#   (Settings → Status bar).
#chamber:
#   The heater or sensor shown as chamber in the status bar, e.g.
#   "heater_generic chamber" or "temperature_sensor enclosure".
#   Found and written like "light".
```

### [preset]

A temperature preset. The Thermal page shows the first four. Presets are set only in this file. The defaults are PLA
210/60, PETG 240/80, ABS 250/105 and TPU 225/50; if every preset is commented out, there are none.

```ini
[preset PLA]
extruder:
bed:
#   Target temperatures in °C. These parameters must be provided.
```

### [step_choices]

The step sizes the screen offers. Each list is sorted and freed of duplicates; values not above zero are left out. A
list without a usable value or with too many values falls back to the default, and the log names the option.

```ini
[step_choices]
#move_mm: 0.1, 1, 10, 50, 100
#   Motion, in mm. At most six values.
#z_offset_mm: 0.005, 0.01, 0.025, 0.05, 0.1
#   Z offset (babysteps), in mm. At most six values.
#temperature: 1, 5, 10, 25
#   Thermal, in °C. At most six values.
#extrude_mm: 5, 10, 25, 50, 100
#   Filament, in mm. Lengths above Klipper's
#   max_extrude_only_distance are shown disabled. At most six values.
#extrude_speed: 1, 2, 5, 10
#   Filament, in mm/s. At most six values.
#manual_probe_mm: 0.005, 0.02, 0.2, 2
#   Paper test, fixed steps in mm, each offered as minus and plus. At
#   most four values. Below them Klipper's own steps TESTZ Z=-- - + ++
#   (halfway or all the way to the height tried, at most 0.2 each).
```

### [backlight]

Brightness and standby, see [Brightness and standby](#brightness-and-standby).

```ini
[backlight]
#device:
#   A device under /sys/class/backlight (e.g. intel_backlight or
#   10-0045) or a DDC/CI monitor as ddc:i2c-N. The default is the
#   first backlight by type (firmware, platform, raw), else the first
#   DDC/CI monitor.
#brightness:
#   Brightness in percent, set at the start. Written when changed on
#   the screen. The default leaves the brightness as the system set it.
#off_when_idle_minutes:
#   Turn the screen off after this many minutes without a touch while
#   idle. The default is never.
#off_when_printing_minutes:
#   The same while printing or paused. The default is never.
```

## Log

With the installer or a package the log is `printer_data/logs/sailhand.log`; Mainsail and Fluidd list it under
Machine → logs. It rotates at midnight, keeps three old files and also goes to the journal:

```bash
journalctl -u sailhand -b            # installer
journalctl -u sailhand@$USER -b      # package
```

The normal log holds a header (versions of Sailhand, Moonraker, Klipper and Happy Hare, system, detected hardware),
the connection, Klipper and print state changes, failed commands and warnings. It leaves out user names, network
names and file names; the Moonraker address in the header is replaced.

The verbose log adds every command from the screen with Moonraker's answer and duration, changes of the relevant
Klipper objects (print, homing, Happy Hare, AFC, tool changer, sensors, LED effects; no temperatures or positions),
Klipper's console lines, selected Moonraker notifications, file names, network names and the Moonraker user name. With
the framebuffer fallback it also names touches and writes to the display that take 50 ms or more.
Turn it on for a bug and off again afterwards; it writes more to the SD card:

```ini
[sailhand]
verbose_log: True
```

`RUST_LOG=sailhand_core=trace` also logs every raw Moonraker notification.

## Bug reports

A bug report has three parts:

1. The diagnostic report. On the printer host run:

   ```bash
   ~/sailhand/sailhand --report    # installer
   sailhand --report               # package
   ```

   It writes `sailhand-report.json` to `printer_data/logs` (download it under Machine → logs), else to the current
   folder. `--report <file or folder>` chooses another place.
2. The verbose log: set `verbose_log: True` (see [Log](#log)), restart Sailhand, reproduce the problem once and
   download `sailhand.log`. Add `klippy.log` and `moonraker.log` if Klipper or Moonraker show errors.
3. The steps to reproduce, numbered, and what you expected.

Open the bug on the [issue page](https://github.com/freakydude/sailhand/issues/new/choose) and drag the files into the
form.

The report contains the Sailhand version, system, setup and settings, Moonraker's `server.info` and `printer.info`,
board and OS, the versions from the update manager, the Spoolman status, the last 100 console lines,
`printer.objects.list`, the status of all Klipper objects including `configfile.settings`, Klipper's command list and
what Sailhand detects. It does not contain Moonraker's configuration or stored logins.

Addresses, host names, uuids, serial numbers, CAN uuids, MAC addresses, Wi-Fi names, credentials and the user name in
paths are replaced by `<redacted>`, `<url>`, `<address>`, `<uuid>` or `<mac>`. In free text (console lines, errors)
they are found by pattern, so a bare host name without a domain stays. Look at the file before sharing it.

## Several printers

One Sailhand operates several printers, one at a time. System → Printers lists the printer in use, saved printers
that answer, printers found on the network and saved printers that do not answer. A tap switches and saves; the bin
removes a saved printer with its login and certificate. **Add** takes an address by hand, e.g. `http://voron.local`
behind nginx. A running print goes on when switching.

Printers announce themselves when Moonraker's zeroconf component is enabled in `moonraker.conf`:

```ini
[zeroconf]
```

Sailhand connects to the printer chosen last, else to `--moonraker`, else to `http://127.0.0.1:7125`. If the printer
does not answer, the screen offers the list; it never switches by itself. Hidden macros are kept per printer; presets,
step sizes and display settings apply to all.

## Moonraker login

On the printer host Moonraker usually trusts `localhost` (`trusted_clients`), and no login is needed. Otherwise, for
example with Sailhand on another machine or `force_logins: True`, the screen asks for a login:

- **Log in on the screen** with a Moonraker user. Sailhand keeps only the refresh token, not the password, until it
  expires (`login_timeout`, 90 days by default) or the user logs out. Logging out, also in Mainsail or Fluidd, ends
  every login of that user, so give the display a user of its own.
- **API key** in the credentials file. Moonraker hands it out to a trusted client:

  ```bash
  curl http://localhost:7125/access/api_key
  ```

The credentials are kept per address in `~/.config/sailhand/credentials.json` (Windows:
`%APPDATA%\sailhand\credentials.json`), readable by the owner only, and never in `printer_data`, which Moonraker serves.

```json
{
  "moonraker": {
    "http://printer.local:7125": { "api_key": "<Moonraker's API key>" }
  }
}
```

Newer Moonraker versions also check the host name in the address:

- A trusted display stays trusted under an IP address of the printer, `localhost`, `<hostname>` and `<hostname>.local`.
  Under another name, e.g. `voron.fritz.box`, the screen asks for a login and shows "Unauthorized Host domain". Use one
  of the addresses above or allow the name in `moonraker.conf`.
- Once `allowed_hosts` is set, Moonraker answers only under the names listed there, otherwise the screen shows
  "Moonraker refuses this address". List every name and IP address in use, also `127.0.0.1` for a display on the
  printer host:

  ```ini
  [authorization]
  allowed_hosts:
    127.0.0.1:7125
    voron.fritz.box:7125
  ```

## Encrypted connection (HTTPS)

An `https://` address connects with TLS, e.g. `https://printer.local:7130`. Moonraker serves TLS on `ssl_port` (7130
by default) once `ssl_certificate_path` and `ssl_key_path` are set in its `[server]` section; a reverse proxy such as
nginx works as well. With `http://` the connection, and the password of a login, is not encrypted.

Sailhand offers the post-quantum key exchange X25519MLKEM768 first. The server uses it only if its TLS library knows
it (OpenSSL 3.5 or later); otherwise the connection uses X25519 as before.

A certificate the system trusts (e.g. Let's Encrypt) is accepted. For a self-signed one the screen shows the SHA-256
fingerprint and asks. Compare it on the printer host first:

```bash
openssl x509 -noout -fingerprint -sha256 -in <ssl_certificate_path>
```

Trusted certificates are kept per address in the credentials file. If the printer later presents another one, the
screen shows both fingerprints and asks again. To forget a certificate, delete its line:

```json
{
  "moonraker": {},
  "certificates": {
    "https://printer.local:7130": "3F:A1:9C:07:…:5E:22:B0:4D"
  }
}
```

`sailhand --report` uses the trusted certificates as well.

## Displays

The layout is made for 800x480 and works best on 5" or more. In fullscreen other resolutions show the same layout
scaled, e.g. 1024x600 on 7" or 480x272 on 4.3". A desktop window is at least 800x480; a larger one shows more room
instead of scaling. Tested displays are listed under [Tested setups](hardware.md#tested-setups). Own layouts for 7"
and 4.3" are planned.

## Network settings

Moonraker reports the network but cannot change it, so Sailhand talks to NetworkManager over D-Bus. Wi-Fi (connect
including WPA3 and hidden networks, forget, on and off) and Ethernet (connect, disconnect) are offered when:

- Sailhand runs on Linux with NetworkManager (default on Raspberry Pi OS Bookworm and newer);
- Moonraker runs on the same host (`localhost`), so the changed network is the printer's;
- the user is in the group `netdev`, which the polkit rule `50-sailhand.rules` allows the NetworkManager actions.

The installer sets up both. With a package add the user yourself and restart Sailhand:

```bash
sudo usermod -aG netdev $USER
```

Otherwise the page only shows the host's interfaces and addresses as Moonraker reports them. Changing the network
while printing asks first, since the connection may drop.

## Brightness and standby

Displays whose backlight Linux controls (`/sys/class/backlight`: DSI displays such as the Raspberry Pi Touch Display,
SPI displays with a backlight pin, laptops) get a **Display** row in the light panel of the status bar: a brightness
slider (10–100 %) and **Off**. System → Settings → Display sets when the screen turns off by itself, separately for
idle and printing; both are **Never** by default.

The next touch wakes the screen and does nothing else; touches in the next half second are ignored as well. The
printer wakes it too: a print starts, pauses, resumes, ends or fails, a macro shows a prompt, Klipper shuts down, the
connection drops or Klipper answers with an error (`!!`).

The backlight needs the udev rule `70-sailhand-backlight.rules` and the user in the group `video`. The installer sets
up both; with a package add the user yourself:

```bash
sudo usermod -aG video $USER
```

**HDMI and DisplayPort monitors** are controlled over DDC/CI when `ddcutil` is installed and the user is in the group
`i2c` (the installer adds it):

```bash
sudo apt install ddcutil     # or: sudo pacman -S ddcutil
```

The first monitor that answers is used; `device: ddc:i2c-N` chooses another, and the log lists them. **Off** uses the
monitor's power mode, or dims to 0 without one. A monitor that stops answering DDC once off cannot be woken by a touch;
the log says so, and standby is then not offered. DDC takes about a tenth of a second per command.

Displays without DDC/CI and without `/sys/class/backlight`, such as the BTT HDMI5, show neither slider nor standby.

The log names every backlight found, the one used, and why the screen turned off or on.
