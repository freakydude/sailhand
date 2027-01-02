# Calibration

Actions → Setup leads through the calibration of the printer. Sailhand starts Klipper's own commands and shows the
results beside the configured values. Every step can be run on its own.

![Paper test](screenshots/calibrate.png)

## What you can calibrate

A topic appears when the printer has the hardware for it.

| Topic                | What you can do                                                                               |
| -------------------- | --------------------------------------------------------------------------------------------- |
| Check                | Test endstops, steppers, probe and accelerometer before the first move                        |
| Heaters              | PID tuning of every heater                                                                    |
| Rotation distance    | Extruders, Happy Hare gates and AFC lanes, [see below](#rotation-distance)                    |
| Z height             | Paper test for the Z endstop and the probe, first layer with babysteps, apply the offset      |
| Probe                | Accuracy, X and Y offset                                                                      |
| Eddy probe           | Position, drive current, heights, tap and thermal drift, each saved before the next needs it  |
| Load cell            | Diagnose, calibrate with a known weight, test tap                                             |
| Leveling             | Gantry level, Z tilt, delta calibration, bed screws with the turns for each screw             |
| Bed mesh             | Measure, also adaptive; see the map; load, save and remove profiles                           |
| Resonances           | Input shaper per axis, with the suggested `max_accel`                                         |
| Endstop phase        | Read and keep the phases                                                                      |
| Filament changer     | Encoder, other gates and bowden (Happy Hare); lane to hub, bowden and TD-1 (AFC)              |

| ![Bed mesh](screenshots/bed-mesh.png) | ![PID tuning](screenshots/pid-tune.png) | ![Eddy probe](screenshots/eddy-probe.png) |
| ------------------------------------- | --------------------------------------- | ----------------------------------------- |
| The bed as a map                      | New values beside the old ones          | The tap step of an Eddy probe             |

## Rotation distance

Extruders, Happy Hare gates and AFC lanes with their own stepper are all measured the same way:

1. Take the tube off behind the gear, so that the filament comes straight out.
2. Mark the filament before the inlet of the gear, at the distance set in **Mark at**.
3. Extrude the length.
4. Enter what is left to the mark. The new rotation distance appears beside the one in use.

- One measurement is enough. More are averaged, as long as the rotation distance in use stays the same.
- You can choose 1, 3, 5 or 10 mm/s. An AFC lane without `[force_move]` moves at AFC's own speed.
- An extruder extrudes hot. With `[force_move]` and `enable_force_move: True` it can also run cold, with the nozzle
  removed; Sailhand asks first.
- With an encoder, its length stands beside each measurement. From three on, one that does not match is marked.

| Gear            | Keep the new value                                                        |
| --------------- | ------------------------------------------------------------------------- |
| Happy Hare gate | **Save**, Happy Hare keeps it; with an encoder, calibrate that next       |
| Extruder        | **Set** uses it until the next restart; enter it in the config to keep it |
| AFC lane        | Enter it in the config                                                    |

## A good order for a new printer

1. **Check:** does every endstop, stepper and sensor answer?
2. **Heaters:** PID tuning of nozzle and bed.
3. **Leveling**, then **Z height** with the paper test.
4. **Bed mesh.**
5. **Rotation distance** of the extruder and, with a filament changer, of its gears.
6. **Resonances**, if an accelerometer is connected.

## Keep the results

- Most results are kept with **Save config**, which restarts Klipper.
- Three do not go into the config by themselves; copy them there: the rotation distance of an extruder or an AFC lane,
  the X and Y offset of the probe, and `max_accel`.
- Happy Hare and AFC save what they measure themselves, apart from the rotation distance of an AFC lane.

## Extra packages for Klipper

Two topics need Python packages in Klipper's environment (`~/klippy-env`) that a default install lacks:

- **Resonances:** NumPy, see
  [Klipper: Software installation](https://www.klipper3d.org/Measuring_Resonances.html#software-installation).
- **Load cell**, only for a load cell probe with the continuous tare filter: SciPy, see
  [Klipper: Installing SciPy](https://www.klipper3d.org/Load_Cell.html#installing-scipy).
