# Spoolman

[Spoolman](https://github.com/Donkie/Spoolman) appears as soon as Moonraker's `spoolman` component is
[configured](https://moonraker.readthedocs.io/en/latest/configuration/#spoolman).

![Spool picker](screenshots/spool-picker.png)

## What you can do

- See the spool in use and its weight left on the print page.
- Choose a spool for a gate, a lane, a head or the extruder.
- Correct the weight left by weighing the spool.
- Heat to the temperatures of the spool in use with one tap.
- See before a print whether the spool has enough filament and the right material.

| ![Hints before a print](screenshots/spool-hints.png) | ![Preset of the spool](screenshots/temperature-spool.png) |
| ---------------------------------------------------- | --------------------------------------------------------- |
| What differs between file and spools                 | The first preset belongs to the spool in use              |

## Which spool is booked

Moonraker books the extruded filament on one active spool. Who sets it depends on your setup:

| Setup                              | The active spool is set by                                       | To set up                                              |
| ---------------------------------- | ---------------------------------------------------------------- | ------------------------------------------------------ |
| One extruder                       | you, on the Filament page                                        | nothing                                                |
| [Happy Hare](happy-hare.md)        | Happy Hare, when loading (not with `spoolman_support: off`)      | [`spoolman_support`](happy-hare.md#set-up-spoolman)    |
| [AFC](afc.md)                      | AFC, when loading                                                | nothing                                                |
| [Tool changer](tool-changers.md)   | your tool change macro                                           | [two macros](tool-changers.md#spools-of-tool-heads)    |

If the loaded spool is not the active one, the tile shows a warning. Tap it, tap **Active spool**, choose the spool and
press **Use**.

## Take from Spoolman

Happy Hare and AFC keep their own copy of material, colour and temperature. Sailhand shows this copy, because the
printer works with it, and never overwrites it by itself. If it differs from the spool, the dialog shows both and offers
**Take from Spoolman**.

> [!WARNING]
> With Happy Hare this refreshes every gate. Do not use it during a print.

## Limits

- Consumption of several heads at the same time needs
  [moonraker#1057](https://github.com/Arksine/moonraker/issues/1057) (open).
- Changes made in Spoolman show up within 60 seconds.
