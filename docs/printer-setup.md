# Slicer and macros

Sailhand works with any Klipper printer as it is. This document describes the slicer settings and macros that let it
show and offer more. Sailhand calls macros by name with their documented parameters and makes no assumption about
what they do; where a macro is missing, its button does not appear.

## Slicer settings

### Thumbnails

The file list and the print page show the slicer's thumbnail in a square. Sailhand takes the sharpest thumbnail of the
file, so a small one for the list and a square one for the print page are enough. In PrusaSlicer or OrcaSlicer:

```text
32x32/PNG, 300x300/PNG
```

### Layers

Klipper knows the layers only when the slicer reports them. Then the print page shows the current layer and the
number of layers, and the [layer pause](#pause-at-a-layer) is available. Without them the number of layers is an
estimate (marked `~`) and there is no current layer. The heights need no setup: the current height is the Z of the
file, the maximum the object height.

In PrusaSlicer, SuperSlicer and OrcaSlicer (Printer settings → Custom G-code), add as first line of Start G-code:

```text
SET_PRINT_STATS_INFO TOTAL_LAYER=[total_layer_count]
```

and to After layer change G-code:

```text
SET_PRINT_STATS_INFO CURRENT_LAYER={layer_num + 1}
```

For other slicers see the documentation of [Mainsail](https://docs.mainsail.xyz/slicers/prusaslicer/) or
[KlipperScreen](https://klipperscreen.readthedocs.io/en/latest/Quicktips/).

### Excluding objects

Add to `printer.cfg`:

```ini
[exclude_object]
```

Then either turn on the slicer's option to label objects for Klipper (it writes `EXCLUDE_OBJECT_DEFINE`), or let
Moonraker label them in `moonraker.conf`:

```ini
[file_manager]
enable_object_processing: True
```

When the file defines the outlines of the objects, the Objects dialog draws them on a map of the bed; otherwise it
lists them by name.

The screenshots show a benchy in Sailhand's accent colour: filament colour `#FD7E14` in the slicer.

## Macros

No macro is required. Pause, resume and cancel go through Moonraker's print API, which runs `PAUSE`, `RESUME` and
`CANCEL_PRINT` (from `[pause_resume]` or the macros that replace them).

Macros Sailhand uses when they exist:

| Macro                                        | Source                                                         | Used for                                                     |
| -------------------------------------------- | -------------------------------------------------------------- | ------------------------------------------------------------ |
| `LOAD_FILAMENT`, `UNLOAD_FILAMENT`           | naming convention of [KlipperScreen][ks-macros], Mainsail, Fluidd | Load and Unload without Happy Hare ([below](#load-and-unload-filament)) |
| `SET_PAUSE_NEXT_LAYER`, `SET_PAUSE_AT_LAYER` | [mainsail-config][mainsail-config] `client.cfg`, v1.1.0 or newer | [Pause at a layer](#pause-at-a-layer)                     |
| `T0` … `Tn`                                  | your macros, or a plugin that registers them                    | Before a print, a tool of the file without its `T<n>` is marked |

Macro variables Sailhand reads, only under exactly these names:

| Macro                  | Variables                            | Source                                                          | Used for                                     |
| ---------------------- | ------------------------------------ | --------------------------------------------------------------- | -------------------------------------------- |
| `SET_PRINT_STATS_INFO` | `pause_next_layer`, `pause_at_layer` | [mainsail-config][mainsail-config] `client.cfg`, v1.1.0 or newer | the planned layer pause                      |
| `T0` … `Tn`            | `spool_id`, `active`                 | Fluidd (v1.28.0+) and Mainsail (v2.13.0+)                       | [Spools of tool heads](#spools-of-tool-heads) |

All other macros appear in Actions → Macros, except names starting with `_` and macros that replace a built-in
command (`rename_existing`). Parameters are read from the template (`params.NAME`, with `|default(...)` as
placeholder); none is treated as required.

[ks-macros]: https://github.com/KlipperScreen/KlipperScreen/blob/master/docs/macros.md
[mainsail-config]: https://github.com/mainsail-crew/mainsail-config

### Load and unload filament

Without Happy Hare, **Load** and **Unload** on the Filament page run `LOAD_FILAMENT` and `UNLOAD_FILAMENT` without
parameters, so every parameter needs a default. KlipperScreen has
[example macros](https://klipperscreen.readthedocs.io/en/latest/macros/). With Happy Hare the buttons load and unload
through the MMU.

### Pause at a layer

A tap on the layer tile of the print page plans a pause. For the next layer and for a later one, Sailhand sends:

```text
SET_PAUSE_NEXT_LAYER ENABLE=1
SET_PAUSE_AT_LAYER ENABLE=1 LAYER=46
```

Taking the plan back sends `ENABLE=0`.

Both macros come with mainsail-config's `client.cfg`, which most Mainsail installations include:

```ini
[include mainsail.cfg]
```

The tile offers the pause while a print runs, one of the macros exists and the slicer reports the
[layers](#layers). The heights shown per layer are estimates (`~`): the current height plus the layer height per
layer, wrong with variable layer heights. A pause planned in another client shows as well, read from the variables of
`SET_PRINT_STATS_INFO`; a `SET_PRINT_STATS_INFO` without them shows no plan.

### Spools of tool heads

Moonraker knows one active spool. On a tool changer each head has a spool, which Fluidd and Mainsail keep in the
variable `spool_id` of the head's macro. Sailhand follows this convention. Declare the variables in your tool macros:

```ini
[gcode_macro T0]
variable_spool_id: None
variable_active: False
gcode:
  # your tool change, e.g. a call of the plugin's command
```

Choosing a spool for a head sends what Fluidd and Mainsail send; the second line only with `[save_variables]`:

```text
SET_GCODE_VARIABLE MACRO=T0 VARIABLE=spool_id VALUE=12
SAVE_VARIABLE VARIABLE=t0__spool_id VALUE=12
```

The saved name is lower case, as in Fluidd v1.32.0+ and Mainsail v2.14.0+. Restoring it at start-up is up to your
macros. A tool changer plugin that registers `T<n>` itself skips names a `gcode_macro` already has, so the variable
needs a `T<n>` macro of your own that calls the plugin's tool change.

When `active` is true, choosing a spool for the head also sets Moonraker's active spool. Moonraker books the extruded
filament on that spool, so the tool change has to set it at every head change. Add the macros from the
[Moonraker documentation](https://moonraker.readthedocs.io/en/latest/configuration/#setting-the-active-spool-from-klipper):

```ini
[gcode_macro SET_ACTIVE_SPOOL]
gcode:
  {% if params.ID %}
    {% set id = params.ID|int %}
    {action_call_remote_method(
       "spoolman_set_active_spool",
       spool_id=id
    )}
  {% else %}
    {action_respond_info("Parameter 'ID' is required")}
  {% endif %}

[gcode_macro CLEAR_ACTIVE_SPOOL]
gcode:
  {action_call_remote_method(
    "spoolman_set_active_spool",
    spool_id=None
  )}
```

and call it in `T<n>` after the head has changed:

```text
SET_ACTIVE_SPOOL ID={printer["gcode_macro T0"].spool_id}
```

## Setup helpers

Some helpers under Actions › Setup need Python packages in Klipper's environment (`~/klippy-env`), which a default
install lacks:

- Resonances (`SHAPER_CALIBRATE`): NumPy, see
  [Software installation](https://www.klipper3d.org/Measuring_Resonances.html#software-installation).
- Load cell: SciPy, only when the load cell probe uses the continuous tare filter, see
  [Installing SciPy](https://www.klipper3d.org/Load_Cell.html#installing-scipy). Klipper's guide gives
  `~/klippy-env/bin/pip install scipy`.

## Spoolman

Moonraker books the extrusion on one active spool; this works in every setup once Spoolman is configured. The setups
differ in who sets the active spool and where material, colour and temperature are kept: in Happy Hare's gate map, in
the AFC lane, or (tool changer, single extruder) nowhere but Spoolman.

Sailhand shows the copy the printer works with and adds what only Spoolman knows (weight left, all colours of a
multi-colour spool). It never overwrites the copy by itself. If spool and copy differ, the dialog shows both and offers
**Take from Spoolman**.

Spoolman with Happy Hare in `push` and `readonly` runs on a real printer; the other modes, AFC and tool changers were
checked against the simulated printer.

### Happy Hare

`spoolman_support` in `[mmu_parameters]` decides who leads. `push` is recommended:

```ini
[mmu_parameters]
spoolman_support: push
```

| Mode       | Spool at the gate | Assigning a spool              | Material, colour, temperature          |
| ---------- | ----------------- | ------------------------------ | -------------------------------------- |
| `off`      | none; the active spool is chosen at the extruder | –               | editable                               |
| `readonly` | yes               | `MMU_GATE_MAP GATE= SPOOLID=`  | editable without a spool, else read-only |
| `push`     | yes               | `MMU_GATE_MAP GATE= SPOOLID=`  | editable without a spool, else read-only |
| `pull`     | yes               | `MMU_SPOOLMAN GATE= SPOOLID=`  | read-only, taken from Spoolman         |

- `push`: Happy Hare keeps the assignment and writes it to Spoolman.
- `pull`: Spoolman leads.
- `readonly`: Happy Hare 4.2 and older does not fetch values after Moonraker has started
  ([#1571](https://github.com/moggieuk/Happy-Hare/issues/1571), fixed in 4.3); see
  [Troubleshooting](troubleshooting.md#colours-or-materials-from-spoolman-are-missing-at-the-gates).

**Take from Spoolman** sends `MMU_SPOOLMAN REFRESH=1`: every gate gets the values of its spool. Do not use it during a
print. Sailhand compares material, first colour and nozzle temperature (the larger of `settings_extruder_temp` and
`default_extruder_temp`, as Happy Hare does).

Except in `off`, Happy Hare sets the active spool after loading and clears it when unloading starts.

To keep Happy Hare's console output short (Sailhand draws gates and filament path itself), set in
`mmu_parameters.cfg`. This affects every client:

```ini
log_level: 0            # console: essential messages and errors only
log_file_level: 2       # mmu.log keeps the details
log_visual: 0           # no filament path picture in the console
log_startup_status: 0   # no gate table at startup
log_statistics: 0       # no statistics after each tool change
```

### AFC

A spool is assigned with `SET_SPOOL_ID`. With a spool, material, colour and temperature are read-only; AFC takes them
from Spoolman at every restart. **Take from Spoolman** sends `SET_SPOOL_ID` with the same ID. AFC sets the active spool
when a lane is loaded into a tool.

Without Spoolman Sailhand shows AFC's own weight left, marked `~`; a lane without data starts at 1000 g.

### Tool changers

klipper-toolchanger and klipper-toolchanger-easy have no Spoolman support of their own. Set up
[Spools of tool heads](#spools-of-tool-heads), including `variable_active` and `SET_ACTIVE_SPOOL`.

### The active spool

With Spoolman connected, filament loaded and the printer at rest, Sailhand compares the spool in use (the loaded
gate, the loaded lane or the mounted head) with Moonraker's active spool. If they differ, the tile shows a warning and
the dialog offers **Set as active spool**.

### Limits

- Moonraker has one active spool. Consumption per head at the same time needs
  [moonraker#1057](https://github.com/Arksine/moonraker/issues/1057) (open).
- Moonraker does not report spool changes; Sailhand reads the spools again every 60 seconds.
- `color` of a `T<n>` macro is not read.
- Happy Hare's `update_t_macros` writes `spool_id` and `color` to `gcode_macro T0` up to the number of gates and does
  not check whether a macro is a head of a tool changer. If heads and Happy Hare tools share the names `T<n>`, the
  spool of a head can be overwritten.
