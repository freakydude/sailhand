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
| Extruder             | Find the rotation distance: extrude, measure, enter what is left                              |
| Z height             | Paper test for the Z endstop and the probe, first layer with babysteps, apply the offset      |
| Probe                | Accuracy, X and Y offset                                                                      |
| Eddy probe           | Position, drive current, heights, tap and thermal drift, each saved before the next needs it  |
| Load cell            | Diagnose, calibrate with a known weight, test tap                                             |
| Leveling             | Gantry level, Z tilt, delta calibration, bed screws with the turns for each screw             |
| Bed mesh             | Measure, also adaptive; see the map; load, save and remove profiles                           |
| Resonances           | Input shaper per axis, with the suggested `max_accel`                                         |
| Endstop phase        | Read and keep the phases                                                                      |
| Filament changer     | Gear, encoder and bowden (Happy Hare); lane to hub, bowden and TD-1 (AFC)                     |

| ![Bed mesh](screenshots/bed-mesh.png) | ![PID tuning](screenshots/pid-tune.png) | ![Eddy probe](screenshots/eddy-probe.png) |
| ------------------------------------- | --------------------------------------- | ----------------------------------------- |
| The bed as a map                      | New values beside the old ones          | The tap step of an Eddy probe             |

## A good order for a new printer

1. **Check:** does every endstop, stepper and sensor answer?
2. **Heaters:** PID tuning of nozzle and bed.
3. **Leveling**, then **Z height** with the paper test.
4. **Bed mesh.**
5. **Extruder:** rotation distance.
6. **Resonances**, if an accelerometer is connected.

## Keep the results

- Most results are kept with **Save config**, which restarts Klipper.
- Three do not go into the config by themselves; copy them into `printer.cfg`: the rotation distance, the X and Y offset
  of the probe, and `max_accel`.
- Happy Hare and AFC save what they measure themselves.

## Extra packages for Klipper

Two topics need Python packages in Klipper's environment (`~/klippy-env`) that a default install lacks:

- **Resonances:** NumPy, see
  [Klipper: Software installation](https://www.klipper3d.org/Measuring_Resonances.html#software-installation).
- **Load cell**, only for a load cell probe with the continuous tare filter: SciPy, see
  [Klipper: Installing SciPy](https://www.klipper3d.org/Load_Cell.html#installing-scipy).
