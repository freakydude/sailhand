# AFC

Sailhand works with [AFC](https://github.com/AFCProject/AFC-Klipper-Add-On), for example on a Box Turtle.

![Lanes of a Box Turtle](screenshots/afc-lanes.png)

## What you can do

- See every lane with material, colour and weight left, one page per unit.
- Tap a lane to load or unload it and to choose its spool.
- Follow the filament from the lane through the hub to the head.
- Map tools to lanes on Changer → Tools.
- After a problem: **Clear error** and **Back to hub** on Changer → Service.
- [Calibrate](calibration.md) lane to hub, bowden and TD-1.
- With AFC's own tool changer: see and change the heads, as with other [tool changers](tool-changers.md).

![Tool map with AFC](screenshots/changer-afc-tools.png)

## Nothing to set up

Sailhand needs no settings for AFC. Good to know:

- With a spool, material, colour and temperature come from Spoolman and are read-only. AFC reads them again at every
  restart; **Take from Spoolman** does it at once.
- Without a spool the temperature comes from the lane, else from its material in `default_material_temps`.
- Without Spoolman the weight left is AFC's own count, marked `~`; a lane without data starts at 1000 g.
