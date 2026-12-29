# Happy Hare

Sailhand works with a current [Happy Hare](https://github.com/moggieuk/Happy-Hare) v4. An older one shows a notice.

![Gates tab with filament path and buffer](screenshots/mmu.png)

## What you can do

- See every gate with material, colour, weight left and the tools it feeds.
- Tap a gate to select, load, preload, check or eject it and to choose its spool.
- Follow the filament from the gate to the nozzle while it moves (Happy Hare 4.3 and newer).
- See early when the filament tangles or clogs: buffer and FlowGuard share one scale.
- Map tools to gates and see EndlessSpool on Changer → Tools.
- Go on after a problem with **Recover** and **Unlock**, right on the print page.
- Home, check all gates, or move the servo on Changer → Service.

Several units get a page each.

| ![Gate dialog](screenshots/gate-dialog.png) | ![Tool map](screenshots/mmu-tools.png)      | ![Tangle prevention](screenshots/print-tangle-boost.png) |
| ------------------------------------------- | ------------------------------------------- | -------------------------------------------------------- |
| A tap on a gate                             | T3 moved to gate 1, EndlessSpool on         | Tangle prevention raises the gear current                |

## Set up Spoolman

Let Happy Hare keep the spools of the gates and write them to Spoolman:

```ini
[mmu_parameters]
spoolman_support: push
```

Happy Hare then also sets the active spool when it loads and clears it when it unloads.

<details>
<summary>All modes of <code>spoolman_support</code></summary>

| Mode       | Spool at the gate | Assigning a spool              | Material, colour, temperature          |
| ---------- | ----------------- | ------------------------------ | -------------------------------------- |
| `off`      | none; the active spool is chosen at the extruder | –               | editable                               |
| `readonly` | yes               | `MMU_GATE_MAP GATE= SPOOLID=`  | editable without a spool, else read-only |
| `push`     | yes               | `MMU_GATE_MAP GATE= SPOOLID=`  | editable without a spool, else read-only |
| `pull`     | yes               | `MMU_SPOOLMAN GATE= SPOOLID=`  | read-only, taken from Spoolman         |

- `push`: Happy Hare keeps the assignment and writes it to Spoolman.
- `pull`: Spoolman leads.
- `readonly`: Happy Hare 4.2 and older misses changes, see
  [Troubleshooting](troubleshooting.md#colours-or-materials-from-spoolman-are-missing-at-the-gates).

</details>

If a gate and its spool differ, the gate dialog shows both and offers **Take from Spoolman**. Compared are material,
first colour and nozzle temperature.

## Quieter console

Sailhand draws gates and filament path itself, so Happy Hare can write less to the console. In `mmu_parameters.cfg` (this
affects every client):

```ini
log_level: 0            # console: essential messages and errors only
log_file_level: 2       # mmu.log keeps the details
log_visual: 0           # no filament path picture in the console
log_startup_status: 0   # no gate table at startup
log_statistics: 0       # no statistics after each tool change
```
