# Bug reports

With these three parts most bugs can be found without asking back. Issues in German are welcome too.

## What to send

1. The diagnostic report. On the printer host run:

   ```bash
   ~/sailhand/sailhand --report    # installer
   sailhand --report               # package
   ```

   It writes `sailhand-report.json` to `printer_data/logs` (download it under Machine → logs), else to the current
   folder. `--report <file or folder>` chooses another place.
2. The verbose log: set `verbose_log: True` (see [Log](#log)), restart Sailhand, reproduce the problem once and
   download `sailhand.log`. Add `klippy.log` and `moonraker.log` if Klipper or Moonraker show errors, and
   `mmu.log` with Happy Hare.
3. The steps to reproduce, numbered, and what you expected.

On Android, System → Settings → Logs → **Export log** takes the place of the first two.

Open the bug on the [issue page](https://github.com/freakydude/sailhand/issues/new/choose) and drag the files into the
form.

## What the report contains

The report contains the Sailhand version, system, setup and settings, Moonraker's `server.info` and `printer.info`,
board and OS, the versions from the update manager, the Spoolman status, the last 100 console lines,
`printer.objects.list`, the status of all Klipper objects including `configfile.settings`, Klipper's command list and
what Sailhand detects. It does not contain Moonraker's configuration or stored logins.

Addresses, host names, uuids, serial numbers, CAN uuids, MAC addresses, Wi-Fi names, credentials and the user name in
paths are replaced by `<redacted>`, `<url>`, `<address>`, `<uuid>` or `<mac>`. In free text (console lines, errors)
they are found by pattern, so a bare host name without a domain stays. Look at the file before sharing it.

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
