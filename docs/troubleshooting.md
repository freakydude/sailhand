# Troubleshooting

This document lists common problems and their solutions. If none helps, ask on
[Discord](https://discord.gg/Ja2cxCcmJQ) or open an issue with the diagnostic report and the verbose log (see
[Bug reports](configuration.md#bug-reports)).

## Where is the log?

`printer_data/logs/sailhand.log`, next to `klippy.log`; Mainsail and Fluidd list it under Machine → logs. The service
also writes to the journal:

```bash
systemctl status sailhand            # installer; package: sailhand@$USER
journalctl -u sailhand -b
```

For more detail turn on the [verbose log](configuration.md#log).

## The display stays black or shows the text console

- Check that the service runs and read the end of the log:

  ```bash
  systemctl status sailhand
  ```

- After changing the display, run the installer again. It chooses between `cage` (needs `/dev/dri/card*`) and the
  [framebuffer fallback](install.md#framebuffer-fallback):

  ```bash
  ~/sailhand/install.sh
  ```

- Two kiosks compete for `tty1`, e.g. the installer and a package at the same time. Remove one.
- Graphics driver trouble: start with `SLINT_BACKEND=winit-software` (see [Command line](configuration.md#command-line)).

## "Moonraker not reachable" or "Moonraker wants a login"

- Check the address on System → Printers. On the printer host it is usually `http://127.0.0.1:7125`.
- Check that Moonraker runs:

  ```bash
  systemctl status moonraker
  ```

- For a login, see [Moonraker login](configuration.md#moonraker-login).

## Everything is too small or too large

The layout is made for 800x480 and scaled in fullscreen. Set the scale by hand with `SLINT_SCALE_FACTOR` (see
[Command line](configuration.md#command-line)).

## Touch is rotated or off target

- Picture and touch upside down or on their side: [turn the display](install.md#turning-the-display) with the
  installer. On SPI displays leave the driver at `rotate=0`.
- Taps land beside the finger on a resistive panel: [calibrate the touch panel](install.md#calibrating-the-touch-panel).
- Picture turned but taps land turned: a touch calibration in `/etc/udev/rules.d/99-touch-calibration.rules` sets
  the same libinput matrix and wins. Please report your display in a
  [hardware support issue](https://github.com/freakydude/sailhand/issues/new/choose).

## A function is missing

Functions appear only when the printer has them:

| Function                          | Needs                                                                                     |
| --------------------------------- | ----------------------------------------------------------------------------------------- |
| Wi-Fi settings                    | NetworkManager, Moonraker on the same host, user in `netdev` ([Network settings](configuration.md#network-settings)) |
| Brightness and standby            | a controllable backlight, user in `video` ([Brightness and standby](configuration.md#brightness-and-standby)) |
| Thumbnails, layers, exclude objects | slicer settings ([Slicer settings](printer-setup.md#slicer-settings))                  |
| Gates                             | a current Happy Hare v4; an older one shows a notice                                      |
| Load and Unload                   | `LOAD_FILAMENT` and `UNLOAD_FILAMENT` ([Macros](printer-setup.md#macros))                 |

## Colours or materials from Spoolman are missing at the gates

Happy Hare 4.2 and older with `spoolman_support: readonly` does not fetch values from Spoolman after Moonraker has
started (issue [#1571](https://github.com/moggieuk/Happy-Hare/issues/1571), fixed in 4.3). The gate shows its spool,
but material and colour are missing or old. Update Happy Hare, set `spoolman_support: push`, or press **Take from
Spoolman** after every Moonraker start (not during a print), which sends:

```text
MMU_SPOOLMAN REFRESH=1
```

## Spoolman books on the wrong spool

Moonraker books the extruded filament on one active spool. If the spool in use differs, the tile shows a warning and
the dialog shows **Active spool**: tap it, choose the spool and press **Use**. Happy Hare and AFC set the active spool when loading; on a tool changer the
tool change macro has to call `SET_ACTIVE_SPOOL` (see [Spools of tool heads](printer-setup.md#spools-of-tool-heads)).

## Sailhand is missing from the update list

The installer adds `[update_manager sailhand]` to `moonraker.conf`. If `moonraker.conf` lives elsewhere, add the
section by hand (see [Updates and channels](install.md#updates-and-channels)).
