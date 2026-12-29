# Macros

Sailhand needs no macros. With the right ones it can do more, and your own macros get buttons, forms and dialogs. Put
them into `printer.cfg` or a file it includes, then restart Klipper.

## Load and unload filament

With macros named `LOAD_FILAMENT` and `UNLOAD_FILAMENT`, **Load** and **Unload** appear on the Filament page and, in a
pause, on the print page. Sailhand calls them without parameters, so every parameter needs a default. A simple pair to
adapt to your printer:

```ini
[gcode_macro LOAD_FILAMENT]
gcode:
  {% set length = params.LENGTH|default(50)|float %}
  {% set speed = params.SPEED|default(300)|float %}
  SAVE_GCODE_STATE NAME=load_filament
  M83
  G1 E{length} F{speed}
  RESTORE_GCODE_STATE NAME=load_filament

[gcode_macro UNLOAD_FILAMENT]
gcode:
  {% set length = params.LENGTH|default(50)|float %}
  {% set speed = params.SPEED|default(300)|float %}
  SAVE_GCODE_STATE NAME=unload_filament
  M83
  G1 E-{length} F{speed}
  RESTORE_GCODE_STATE NAME=unload_filament
```

The nozzle has to be hot. For more than 50 mm in one move raise `max_extrude_only_distance` in `[extruder]`. With Happy
Hare the buttons load and unload through the multi-material unit instead.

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
defaults as placeholders:

```ini
[gcode_macro PARK]
gcode:
  {% set z = params.Z|default(20)|float %}
  SAVE_GCODE_STATE NAME=park
  G91
  G1 Z{z} F600
  RESTORE_GCODE_STATE NAME=park
```

This macro gets a form with the field `Z` and the placeholder 20.

- **Hide a macro:** start its name with `_`, or switch it off on System → Settings → Macros.
- Macros that replace a built-in command (`rename_existing`) do not appear.

## A dialog from a macro

A macro can ask something on the screen. The same dialog appears in Mainsail and Fluidd:

```ini
[respond]

[gcode_macro ASK_CLEAN]
gcode:
  RESPOND TYPE=command MSG="action:prompt_begin Clean nozzle"
  RESPOND TYPE=command MSG="action:prompt_text Is the nozzle clean?"
  RESPOND TYPE=command MSG="action:prompt_footer_button Go on|ASK_CLEAN_DONE|primary"
  RESPOND TYPE=command MSG="action:prompt_show"

[gcode_macro ASK_CLEAN_DONE]
gcode:
  RESPOND TYPE=command MSG="action:prompt_end"
  RESPOND MSG="Going on"
```

A button is `label|G-code|colour`. The colour is `primary`, `secondary`, `info`, `warning`, `error`, or a colour of its
own such as `FD7E14` for a filament. Leave out the `#`: Klipper reads the rest of the line as a comment.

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
