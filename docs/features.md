# What you can do

Sailhand shows only what your printer has: without a chamber heater there is no chamber, without a multi-material unit
no gates.

## Print

![Print page with the live picture](screenshots/print.png)

- Watch the print grow in a live picture, drawn from the G-code in your filament colours.
- See the time left, when it ends and how much filament it still needs.
- Start, pause, resume, cancel, and print a file again.
- [Pause at a layer](macros.md#pause-at-a-layer), for example to insert magnets or nuts.
- [Exclude an object](slicer.md#exclude-objects) that came loose and finish the others.
- Check before the start whether the loaded filament fits the file: material, colour and weight. It is a hint and never
  blocks a print.

![A prepared file with the filament check](screenshots/print-prepared.png)

## Motion

| ![Axes](screenshots/move.png) | ![Tune](screenshots/tune.png)       |
| ----------------------------- | ----------------------------------- |
| Jog and home                  | Tune while printing                 |

- Home, level the gantry, jog in steps, or type a position.
- Drive the head with joystick pads.
- Tune while printing: Z offset, speed and flow.
- Try pressure advance, acceleration limits and firmware retraction, and go back to the configured values.

## Thermal

![Thermal page](screenshots/temperature.png)

- Heat nozzle, bed and chamber, by hand or with [presets](configuration.md#preset).
- See how close each heater is to its limit, and its history.
- Set fans and see their speed.

## Filament

![Filament page](screenshots/filament.png)

- Extrude and retract with the length and speed you choose.
- [Load and unload](macros.md#load-and-unload-filament) with your own macros.
- See what the filament sensors report.

## Actions

![Console](screenshots/console.png)

- Run your [macros](macros.md); those with parameters get a form.
- [Calibrate](calibration.md) the printer step by step.
- Type G-code in the console.

## System

![System page](screenshots/system.png)

- Restart Klipper, Moonraker or the host, and switch power devices.
- See what an update brings and install it.
- Switch between [several printers](connection.md#several-printers).
- Connect to [Wi-Fi](connection.md#wi-fi-and-ethernet), set the [brightness](display.md#brightness-and-standby) and
  choose the accent colour.

## On every page

- The emergency stop is always one tap away; it acts at once while the machine moves or calibrates, and asks first during a print or at rest.
- The status bar shows temperatures and messages. A tap on a message leads to where it is dealt with.
- The light symbol opens the [light panel](#light).

## Light

A tap on the light symbol in the status bar opens the light panel.

![Light panel with LEDs and effects](screenshots/light-panel.png)

- Switch the main light. Sailhand finds it by its name, or you [choose it](configuration.md#printer).
- Switch and dim the LEDs that Klipper controls, and switch
  [WLED](https://moonraker.readthedocs.io/en/latest/configuration/#wled) strips through Moonraker.
- Start and stop the effects of [klipper-led_effect](https://github.com/julianschill/klipper-led_effect). Every
  `[led_effect]` of your configuration appears by its name; there is nothing to set up in Sailhand.

## With other projects

| You use                                  | You get                                                        |
| ---------------------------------------- | -------------------------------------------------------------- |
| [Happy Hare](happy-hare.md)              | Gates, filament path, buffer and recovery on the screen        |
| [AFC](afc.md)                            | Lanes, filament path, tool map and recovery on the screen      |
| [klipper-toolchanger](tool-changers.md)  | Heads with nozzle, spool and state; pick up and drop           |
| [Spoolman](spoolman.md)                  | The spool in use, a spool picker and hints before a print      |
| [klipper-led_effect, WLED](#light)       | Effects and strips in the light panel                          |
