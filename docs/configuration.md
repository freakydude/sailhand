# Settings file and command line

Most settings are changed on System → Settings. This page is the reference for the settings file, for what is not on the
screen, and for the command line.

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
#   The longest unused ones go first, those of deleted or changed
#   files at once. 0 keeps none.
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

Brightness and standby, see [Brightness and standby](display.md#brightness-and-standby).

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

## Command line

```text
sailhand [OPTIONS]
```

| Option                 | Meaning                                                                                       |
| ---------------------- | --------------------------------------------------------------------------------------------- |
| `-m, --moonraker <url>` | Moonraker address used until a printer is chosen on System → Printers. The default is `http://127.0.0.1:7125`. |
| `-f, --fullscreen`     | Kiosk mode for a touch screen: fullscreen, no window frame, no mouse pointer. The services start Sailhand with it. |
| `--framebuffer`        | Draw to `/dev/fbN` without `cage` (Linux); implies `--fullscreen`. See [Framebuffer fallback](display.md#spi-displays-framebuffer-fallback). |
| `--settings <file>`    | Settings file. The default is `~/.config/sailhand/settings.conf` (Windows: `%APPDATA%\sailhand\settings.conf`); the installer passes `printer_data/config/sailhand.conf`. |
| `-l, --logfile <file>` | Log file, rotated daily. Without it the log goes to stderr only; the installer passes `printer_data/logs/sailhand.log`. |
| `--report [<file>]`    | Write a [diagnostic report](bug-reports.md) and exit.                                           |
| `--simulate-network`   | Simulated Wi-Fi and Ethernet (development builds only).                                       |
| `--simulate-backlight` | Simulated backlight (development builds only).                                                |

Environment variables:

| Variable                         | Effect                                                                   |
| -------------------------------- | ------------------------------------------------------------------------ |
| `RUST_LOG=debug`                 | Log level; takes precedence over `verbose_log`                           |
| `SLINT_BACKEND=winit-software`   | Software rendering, for trouble with the GPU driver                      |
| `SLINT_SCALE_FACTOR=1.5`         | Fixed scale; turns off fitting the layout to the display                 |
