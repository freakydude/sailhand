# Macros

Sailhand needs no macros. With the right ones it can do more, and your own macros get buttons, forms and dialogs. Put
them into `printer.cfg` or a file it includes, then restart Klipper.

## Load and unload filament

With macros named `LOAD_FILAMENT` and `UNLOAD_FILAMENT`, **Load** and **Unload** appear on the Filament page and, in a
pause, on the print page. A pair for an extruder on the head:

```ini
[gcode_macro LOAD_FILAMENT]
description: Load filament
variable_distance: 50   # mm from the extruder gears to the nozzle
gcode:
  SAVE_GCODE_STATE NAME=load_filament
  M83
  G1 E{distance} F960   # 16 mm/s, down to the nozzle
  G1 E40 F120           # 2 mm/s, until the new colour comes out clean
  RESTORE_GCODE_STATE NAME=load_filament

[gcode_macro UNLOAD_FILAMENT]
description: Unload filament
variable_distance: 50   # mm, enough to clear the gears
gcode:
  SAVE_GCODE_STATE NAME=unload_filament
  M83
  G1 E10 F120           # 2 mm/s, a little forward for a clean tip
  G1 E-20 F480          # 8 mm/s, out of the melt zone
  G1 E-{distance} F960  # 16 mm/s, and out
  RESTORE_GCODE_STATE NAME=unload_filament
```

- The speeds are the defaults of Happy Hare. `F` is in mm per minute: `F120` is 2 mm/s.
- Set both distances to your printer; from the gears to the nozzle it is 50 to 100 mm on most heads. Klipper refuses more than 50 mm in one move until you raise
  `max_extrude_only_distance` in `[extruder]`, for example with a bowden tube.
- Heat the nozzle first; Klipper refuses to extrude when it is cold.
- Sailhand calls the macros without parameters, so parameters of your own need a default.
- With Happy Hare the buttons use the multi-material unit instead.

## Pause at a layer

**Pause at layer** on the print page needs two things:

1. The macros of [mainsail-config](https://github.com/mainsail-crew/mainsail-config) v1.1.0 or newer, which most
   Mainsail installations include already:

   ```ini
   [include mainsail.cfg]
   ```

2. A slicer that [reports the layers](slicer.md#layers).

![Pause at a layer](screenshots/layer-pause.png)

The heights shown per layer are estimates (`~`) and wrong with variable layer heights. A pause planned in Mainsail shows
in Sailhand as well.

## A form for your own macro

Every macro appears on Actions → Macros. Sailhand reads the parameters from the template and shows a form, with the
defaults as placeholders. This one brings the head to the front, to reach the nozzle; its form has the field `HEIGHT`:

```ini
[gcode_macro SERVICE_POSITION]
description: Bring the head to the front
gcode:
  {% set height = params.HEIGHT|default(100)|float %}
  {% set axis_min = printer.toolhead.axis_minimum %}
  {% set axis_max = printer.toolhead.axis_maximum %}
  {% if printer.toolhead.homed_axes != "xyz" %}
    G28
  {% endif %}
  SAVE_GCODE_STATE NAME=service_position
  G90
  {% if printer.toolhead.position.z < height %}
    G1 Z{height} F300
  {% endif %}
  G1 X{(axis_min.x + axis_max.x) / 2} Y{axis_min.y + 10} F3000
  RESTORE_GCODE_STATE NAME=service_position
```

- **Hide a macro:** start its name with `_`, or switch it off on System → Settings → Macros.
- Macros that replace a built-in command (`rename_existing`) do not appear.

## A dialog from a macro

A macro can show a dialog with buttons. It appears in Mainsail and Fluidd as well. This one is for a filament change:
slicers write `M600` where the filament is to be changed, the print pauses, and the dialog offers what comes next. It
uses the two macros [above](#load-and-unload-filament).

```ini
[respond]
[pause_resume]

[gcode_macro M600]
description: Change the filament
gcode:
  PAUSE
  RESPOND TYPE=command MSG="action:prompt_begin Change filament"
  RESPOND TYPE=command MSG="action:prompt_text Unload the old filament, then load the new one."
  RESPOND TYPE=command MSG="action:prompt_button Unload|UNLOAD_FILAMENT"
  RESPOND TYPE=command MSG="action:prompt_button Load|LOAD_FILAMENT"
  RESPOND TYPE=command MSG="action:prompt_footer_button Resume|_M600_RESUME|primary"
  RESPOND TYPE=command MSG="action:prompt_show"

[gcode_macro _M600_RESUME]
gcode:
  RESPOND TYPE=command MSG="action:prompt_end"
  RESUME
```

- Leave out sections and macros your configuration already has; `mainsail.cfg` brings `[respond]` and `[pause_resume]`.
- The head has to leave the print in a pause. The `PAUSE` of `mainsail.cfg` parks it; Klipper's own does not.
- A button is `label|G-code|colour`. The colour is `primary`, `secondary`, `info`, `warning`, `error`, or a colour of
  its own such as `FD7E14` for a filament. Leave out the `#`: Klipper reads the rest of the line as a comment.

## All names Sailhand knows

| Macro or variable                                               | From                                    | Used for                                                    |
| --------------------------------------------------------------- | --------------------------------------- | ----------------------------------------------------------- |
| `LOAD_FILAMENT`, `UNLOAD_FILAMENT`                              | KlipperScreen, Mainsail, Fluidd         | [Load and Unload](#load-and-unload-filament)                |
| `SET_PAUSE_NEXT_LAYER`, `SET_PAUSE_AT_LAYER`                    | mainsail-config v1.1.0+                 | [Pause at a layer](#pause-at-a-layer)                       |
| `SET_PRINT_STATS_INFO`: `pause_next_layer`, `pause_at_layer`    | mainsail-config v1.1.0+                 | showing the planned pause                                   |
| `T0` … `Tn`                                                     | your macros or a plugin                 | a tool of the file without its `T<n>` is marked before a print |
| `T0` … `Tn`: `spool_id`, `active`                               | Fluidd v1.28.0+, Mainsail v2.13.0+      | [Spools of tool heads](tool-changers.md#spools-of-tool-heads) |

Pause, resume and cancel go through Moonraker, which runs your `PAUSE`, `RESUME` and `CANCEL_PRINT`. Everything else
about a macro is a black box to Sailhand.
