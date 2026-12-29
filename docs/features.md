# Features

This document describes each page of Sailhand. A function appears only when the printer has it (detected from
`printer.objects.list` and `server.info`). As in Mainsail, objects whose name starts with `_` are hidden: macros,
heaters, sensors, fans, LEDs, LED effects and filament sensors.

## Navigation and status bar

- The navigation runs down the left edge. Its first entry, Print, shows the printer's state (ready, printing,
  paused, error).
- Every entry comes back to the tab and selection shown last, until Sailhand restarts.
- The status bar shows state, current job, temperatures, light and emergency stop. A tap opens the messages.
- A pause or an error stands with its reason in the status bar on every page; the print page adds only what is not there:
  since when, what to do and what runs out.
- Every message leads to where it is dealt with: a fault to its page, a macro run or calibration to its routine,
  anything else to its line in the console.
- The light symbol opens the light panel: the main light as switch, every LED (`neopixel`, `led`, `dotstar`, …) on,
  off and dimmed, the effects of [led_effect](https://github.com/julianschill/klipper-led_effect), and the
  [display brightness](configuration.md#brightness-and-standby).

## Print

- One large picture of the part, the same place before, during and after a print. Over it a line with layer, height,
  speed and flow, or nozzle and temperatures of a prepared file; below it the progress, the remaining time, the filament
  still needed (in grams where known), when the print ends and the time since the start. What is not known is left out.
- The filaments lie over the picture as tiles: the gates, lanes or heads with material, colour and weight left, or the
  spool in use. Before a print each tool of the file stands beside the filament it would print with.
- Without a job: the four newest files with their picture, materials, print settings and last result; a tap prepares one.
  Their own pictures are drawn one after the other while the page is in sight and no print runs (not on Android).
- **Live print picture**, drawn from the G-code in the filament colours on the bed with a grid: the whole part for a
  prepared file, during the print the finished layers with the current one and the nozzle, afterwards what was
  printed. Dark and grey filaments get a light edge, so they stand out from the bed. Until the picture is ready, or if
  it cannot be made, the slicer's thumbnail shows. Finished pictures are kept: the file has its picture at once the
  next time, and the file list shows it too. On by default, [switched off](configuration.md#sailhand) under System →
  Settings → Display.
- Start, pause, resume and cancel; [pause at a layer](printer-setup.md#pause-at-a-layer); exclude objects, on a map
  of the bed when the slicer defines their outlines.
- In a pause the page offers what helps to go on: **Recover** and **Unlock** with Happy Hare, else **Unload** and
  **Load** with the printer's [macros](printer-setup.md#load-and-unload-filament).
- A print that starts, pauses, resumes or ends, here or from elsewhere, brings up the print page; dialogs opened on
  the display close, a macro's prompt and the message and light panels stay.
- After the end: when it ended, the time from start to end, the filament used, and how far a cancelled or failed print
  got. A print lost in a Klipper shutdown stays as failed until the next one. **Reprint** starts the file again,
  **Clear** takes an ended print or a prepared file off the page.
- File browser with thumbnail, material per tool, nozzle and print time.
- **Prepare** makes a marked file the job of the print page, with its estimates and the filament each tool needs.
  This happens only in Sailhand; Moonraker and other clients notice nothing. **Delete** removes the marked files.
- **Filament check per tool:** colour, material and weight of each tool in the file against the gate or spool it
  prints from. The result is a hint ("2 of 3 tools match"); it never blocks a print. Colour is shown but does not
  decide, since slicers often keep the profile's colour. A yellow frame marks swapped gates in a multi-colour print. A
  tap on a tool shows the comparison and offers: open the gate, change its spool, choose another gate.
- Hints for a nozzle diameter that differs from `nozzle_diameter` and a first-layer temperature above `max_temp`.

| ![A prepared file on the print page](screenshots/print-prepared.png) | ![Pause at a layer](screenshots/layer-pause.png)          |
| -------------------------------------------------------------------- | --------------------------------------------------------- |
| A prepared file with the filament check per tool                     | Pause at a layer, planned for layer 47                    |
| ![Exclude objects on the bed map](screenshots/objects-map.png)       |                                                           |
| Exclude objects: the bed map with the outlines from the slicer       |                                                           |

## Motion

**Axes** tab:

- Jog X, Y and Z with selectable [steps](configuration.md#step_choices); home all, XY or Z; motors off; Quad Gantry
  Level or Z-Tilt when configured.
- A tap on a position opens a number pad to move there; the range Klipper accepts is shown.
- Moves keep the G-code offset, bed mesh and positioning mode (G90/G91) of whoever moved before.

**Pads** tab: two joystick pads instead of the buttons. Drag to move, faster the further you drag; the head stops
about half a second after release. **Max** sets the top speed. The pads keep to the axis range; Z stops at 0, during a
pause at the print height.

While printing, the page opens on Tune; Axes and Pads only show the position. In a pause the axes can be moved, but
homing, leveling and motors off stay locked.

**Tune** tab: Z offset (babysteps, apply to probe or endstop, save), the Z shift of `z_thermal_adjust`, speed
factor and flow factor.

**Expert** tab: pressure advance and smooth time, velocity and acceleration limits, square corner velocity, minimum
cruise ratio and firmware retraction, until the next restart. Change them in steps or tap a value to type it; the
configured value and what Klipper accepts are shown. Values that differ from the configuration are marked and can be
reset.

| ![Tune tab of Motion](screenshots/tune.png)          | ![Expert tab of Motion](screenshots/expert.png)          |
| ---------------------------------------------------- | -------------------------------------------------------- |
| The Tune tab: Z offset, speed factor and flow factor | The Expert tab: a changed acceleration beside its config |

## Actions

Tabs Macros, Setup and Console. Macros and Setup stay open during a print: a macro asks first, and only the setup steps
that move the machine or interrupt the print are locked. While Klipper is not ready, the console alone is open.

**Macros:** the printer's macros with **Run** and the card of the last run from this display (since when, how long,
failed and why, Klipper's answers during the run). Macros with parameters open a form with Klipper's defaults as
placeholders. Hide macros on System → Settings → Macros. A running macro cannot be stopped except by the emergency
stop. A macro's prompt (`action:prompt_*`, as in Mainsail and Fluidd) opens as a dialog; a button colour of its own
(such as a filament colour) shows as the button's left edge.

**Setup:** one helper per topic the printer has the hardware or config for. A helper lists its steps; each can be run
on its own, in any order. Sailhand only starts Klipper's commands.

- Results: each step keeps its last result per printer (the time beside it) until it runs again. Results come from
  Klipper's status (endstops, probe, probe accuracy, toolhead position, values waiting for `SAVE_CONFIG`); only the
  rotation distance, the suggested `max_accel`, the endstop phase report and AFC's lengths are read from the text
  answer. Other answers (e.g. of `MEASURE_AXES_NOISE`, or `PROBE_ACCURACY` on Klipper before its `probe_accuracy` status) show as
  Klipper wrote them. The step shows whether its last run is going, done or failed, with Klipper's reason, and leads
  to the run in the console. Values still waiting for `SAVE_CONFIG` show as pending, also when the console or Mainsail
  started the run.
- Hardware check (helper "Check" in the group Hardware; only looks): endstops (`QUERY_ENDSTOPS`), each stepper buzzed on its own (`STEPPER_BUZZ`, one button
  per stepper), the probe's pin (`QUERY_PROBE`; with a BLTouch also pin down, pin up and touch mode), each
  accelerometer (`ACCELEROMETER_QUERY`).
- Heaters: every heater with `control: pid`, its temperature chart, a target (230 °C nozzle, 70 °C bed) and **PID
  tune**. New values, also from the console or Mainsail, show beside the old ones with **Save config**.
- Extruder (rotation distance): heat to an entered temperature, extrude an adjustable length (at most 80 % of
  `max_extrude_only_distance`, default 100 mm, or less), enter what is left to the mark. The new `rotation_distance` is
  computed and set at once after a confirmation. `SAVE_CONFIG` does not keep it: enter the line in the config by hand;
  **Set again** applies it after a restart.
- Resonances (with `[resonance_tester]` and an accelerometer): query the sensor, measure the axes noise,
  `SHAPER_CALIBRATE` per axis. The suggested shaper per axis and the suggested `max_accel` show beside the configured
  ones (set by hand). Needs NumPy on the printer host, see [Setup helpers](printer-setup.md#setup-helpers).
- Load cell (`[load_cell]`, `[load_cell_probe]`): diagnose (`LOAD_CELL_DIAGNOSTIC`, with saturated samples and wiring
  hints), calibrate with a known weight (`LOAD_CELL_CALIBRATE`, then tare, `CALIBRATE GRAMS=`, accept or abort), a test
  tap for a load cell probe, save config.
- Probe (`[probe]`, `[bltouch]`, `[smart_effector]`, `[load_cell_probe]`): accuracy (`PROBE_ACCURACY`: samples, range,
  average, median and deviation). X/Y offset for `[probe]` and `[bltouch]`: put the probe over a mark, lift Z, move the
  nozzle onto the mark; Sailhand computes `x_offset` and `y_offset` to copy into the config.
- Z height: home, the paper test of the probe or the Z endstop, the first layer (babysteps while it prints), apply
  offset (also during a print; with an Eddy probe to its table or, with tap set up, to `tap_z_offset`), save config.
  With an Eddy probe the paper test is part of its own helper.
- Eddy probe (`[probe_eddy_current]`): follows Klipper's Eddy probe guide: drive current, first setup (Z set by hand
  before a table exists), Z heights (paper test or tap), tap threshold (guess, refine, verify; only with the commands
  present) and thermal drift with `[temperature_probe]` (target temperature, next, complete). Each step shows the
  configured and the pending value.
- Leveling: quad gantry level or Z tilt, `BED_TILT_CALIBRATE`, the basic `DELTA_CALIBRATE` on deltas, bed screws by
  `SCREWS_TILT_CALCULATE` (turns per screw, **measure again** until every screw is under 6 minutes) or the paper test
  `BED_SCREWS_ADJUST`.
- Bed mesh: measure, also adaptive (with `[exclude_object]`; a mesh over objects is not saved), axis twist
  compensation per axis (before measuring), a hint when profiles exist but none is loaded, a coloured map of the
  active mesh, load, save and remove profiles, clear.
- Endstop phase (`[endstop_phase]`): home several times, read the phases, keep the phase of chosen steppers, save
  config.
- Filament changer (Happy Hare or AFC), per gate or lane. Both save what they measure themselves. Open in a pause.
  - Happy Hare: move filament and enter what came out (`MMU_CALIBRATE_GEAR`), encoder, other gates and bowden, each
    only where the unit has it.
  - AFC (`CALIBRATE_AFC`): lane to hub, bowden and TD-1, with the value before. After a failure **Back to hub** pulls
    the lane back. AFC's own dialog stays hidden for calibrations started here.
- A step whose command a macro replaces (`rename_existing`) says "Runs your macro …".

| ![Actions › Setup](screenshots/calibrate.png)                    | ![Bed mesh map](screenshots/bed-mesh.png)                   |
| ----------------------------------------------------------------- | ----------------------------------------------------------- |
| Actions › Setup › Z height: the paper test and its result        | The map of the active bed mesh, with a faulty region framed |
| ![Eddy probe setup](screenshots/eddy-probe.png)                   | ![PID tuning result](screenshots/pid-tune.png)              |
| Eddy probe setup: the tap step                                    | Setup › Heaters: the new values beside the old ones         |

**Console:** G-code history, live answers and a command field. Temperature reports while waiting for a heater are
hidden (the thermometer button shows them).

| ![Actions › Console](screenshots/console.png)            |
| --------------------------------------------------------- |
| Actions › Console: history and command field             |

## Thermal

- Every heater with a target (nozzle, bed, `heater_generic`, `temperature_fan`), presets, − and + within
  `min_temp` and `max_temp`.
- A scale under each temperature shows the distance to `max_temp`, the `verify_heater` tolerance, the target and
  `min_extrude_temp`. The value turns yellow or red near a limit or when a heater leaves its tolerance.
- A tap shows the history of the last 20 minutes from Moonraker's temperature store (heaters and
  `temperature_sensor` only).
- **Fans:** part fan, `fan_generic` with a slider, `heater_fan` and `controller_fan` as bar, rpm where measured. A fan
  turns red when its tachometer reports 0 rpm at a speed where it measured before.
- **Sensors:** every temperature without a target.

## Filament

- Extrude and retract with length and speed, up to `max_extrude_only_distance`.
- `LOAD_FILAMENT` and `UNLOAD_FILAMENT` when present.
- Filament sensors.
- Colours with transparency are drawn over a checkerboard.
- Locked while printing; in a pause it can be used, e.g. to change the filament.

| ![Filament page](screenshots/filament.png)                |
| --------------------------------------------------------- |
| The Filament page: extrude, retract, load and unload      |

## Changer

The Changer page appears with Happy Hare, AFC or a tool changer. Tabs appear where they have content:

- **Heads:** the heads of a [tool changer](#tool-changers).
- **Tools:** which gate or lane each tool takes its filament from, with EndlessSpool (Happy Hare). With a prepared
  file each row shows whether the gate fits. A tool changer alone has no Tools tab.
- **Service:** the rarely needed commands of each changer, below its state.
- **Sensors:** filament sensors that belong to no head (tool changers).

### Happy Hare

Needs a current Happy Hare v4. The Filament page opens on **Gates**; the print page shows the gates as tiles.

- Gates and bypass: status, material, colour, the tools fed by each gate; the bypass with the filament set for it.
- The filament path of the selected gate from gate to nozzle, with sensors, hub, encoder and buffer; during a move the
  position follows the filament (Happy Hare 4.3), in the extruder too (4.3.1).
- While Happy Hare holds a print, the print page offers **Recover** and **Unlock**, and counts down until the nozzle
  heater goes off and until the idle timeout (Happy Hare 4.3).
- Sync-feedback buffer and FlowGuard on one scale from tangle to clog, with a line stating what stands out,
  on the print page too.
- Encoder headroom and flow rate (estimates marked `~`).
- A tap on a gate: select, load, preload, check, eject, pick the spool; set material, colour and temperature when
  there is no spool. Differences to the spool show with **Take from Spoolman**.
- Several units: one page per unit, opening on the unit of the loaded gate.
- **Service:** home, recover, unlock, motors off, check all gates, servo up and down, sync feedback on and off
  (with a buffer).

Settings for a quieter console are in [Slicer and macros](printer-setup.md#happy-hare).

| ![Gates tab](screenshots/mmu.png)                                    | ![FlowGuard line while tangle prevention raises the gear current](screenshots/print-tangle-boost.png) |
| -------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------- |
| The Gates tab: gates, sensors, buffer                                | The print page while tangle prevention raises the gear current                                        |
| ![Gate dialog](screenshots/gate-dialog.png)                          | ![Changer > Tools](screenshots/mmu-tools.png)                                                         |
| A tap on a gate: select, load, preload, check, eject, pick its spool | Changer › Tools: T3 moved to gate 1, EndlessSpool on                                                  |

### AFC

- Lanes as tiles on the **Lanes** tab, one page per unit, with the same dialog as a Happy Hare gate. The temperature is
  the lane's own, else the one of its material in `default_material_temps`.
- The filament path of the selected lane through unit and hub to the head.
- **Tools:** map tools to lanes (`SET_MAP`), reset the map.
- **Service:** AFC's state, **Clear error**, **Back to hub** per lane, **Quiet mode** and, where AFC has it, **Bypass**.
- AFC's own tool changer (`AFC_Toolchanger`) shows its heads as below.

### Tool changers

With klipper-toolchanger or klipper-toolchanger-easy the machine has several heads:

- **Changer › Heads** lists the heads: spool colour, `T<n>`, nozzle temperature and state. **Select** (`T<n>`),
  **Pick up** or **Drop** (`UNSELECT_TOOL`) change the head; locked while printing.
- The **Filament page** follows the mounted head. Its first tab shows the lanes of every head as tiles (**Spools** for a
  tool changer alone, **Gates** or **Lanes** with an MMU), the second tab (`Head`, or the name of the mounted head)
  its nozzle, spool and filament path. With no head mounted it says so.
- A lane of a head that is not mounted still takes a spool. Its dialog says **T1 is not mounted** and offers
  **Pick up T1**. What it offers besides depends on the source:
  - **klipper-toolchanger and -easy**, a head fed directly: the head stays in its dock. The dialog heats its nozzle,
    and **Extrude** and **Retract** turn its extruder. Sailhand switches to that extruder for the move and back
    (`ACTIVATE_EXTRUDER`), so the head does not move. Load and Unload wait for the head to be picked up.
  - **AFC** with its own tool changer: **Load** works as on the mounted head. AFC picks the head up itself, and the
    head that was on the carriage keeps its filament.
  - **Happy Hare**: loading waits until the head is picked up.
- A hint line appears when the changer is not initialized (**Initialize**), reports an error (**Recover**), the
  extruder of the mounted head is not active (**Activate T1**), or selected and detected head differ.
- The status bar shows the nozzle of the selected head, presets heat it, and Fans lists its part fan first.
- Spools per head: see [Spools of tool heads](printer-setup.md#spools-of-tool-heads).
- With an MMU on a head its gates are pages of the first tab ("ERCF · on T0"); heads without a unit are **Direct**.
- **Tools** (with an MMU or AFC) offers **Run T3**: the printer's own `T3` macro.

| ![Heads of a tool changer](screenshots/toolchanger-heads.png) | ![Changer › Service of a tool changer](screenshots/changer-toolchanger-service.png) |
| ----------------------------------------------------------------- | ----------------------------------------------------------------------------------- |
| Changer › Heads: select, pick up or drop a head                   | Changer › Service: state of the tool changer, Initialize and Recover                |
| ![AFC lanes](screenshots/afc-lanes.png)                           | ![Changer › Tools with AFC](screenshots/changer-afc-tools.png)                      |
| The lanes of a Box Turtle (AFC) with the load path                | Changer › Tools: which lane each tool takes its filament from                       |
| ![Filament page of a head](screenshots/toolchanger-filament.png)  | ![Gates of the unit of a head](screenshots/toolchanger-mmu.png)                     |
| The Filament page: a tile per head, the mounted head in the second tab | A tool changer with an MMU per head: the gates of the ERCF on T0                    |

## Spoolman

Appears when Moonraker has the `spoolman` component:

- The spool in use and its weight left on the print page and at each gate; multi-colour filaments as split or
  blended colour fields.
- A spool picker (spools in gates first, then recently used): assign a spool to a gate, or choose the active spool;
  correct the weight by weighing.
- A preset for the spool in use on the Thermal page.
- Before a print, differences between file and spools (material, weight) as a hint.
- A warning **Active spool** when the spool in use differs from Moonraker's active spool; a tap opens the spool picker.

Setup per Happy Hare mode, AFC and tool changer: [Spoolman](printer-setup.md#spoolman).

| ![Spool picker](screenshots/spool-picker.png) | ![Start print with hints](screenshots/spool-hints.png) | ![Spool preset on the Thermal page](screenshots/temperature-spool.png) |
| --------------------------------------------- | ------------------------------------------------------ | -------------------------------------------------------------------------- |
| Spools with colour, material and weight left  | Before a print: what differs between file and spools   | The first preset on the Thermal page belongs to the spool in use       |

## System

- **Machine:** restart Klipper, firmware or the Klipper service; reboot or shut down the host; restart Moonraker;
  power devices.
- **Updates:** Moonraker's update manager; update one component or all. A tap on an entry shows what is coming:
  commits of a repository, the release text of a web client or zip (from GitHub), packages of the system, the
  changelog of a Python package, and hints such as modified files.
- **Printers:** switch between printers, see [Several printers](configuration.md#several-printers).
- **Settings:** display with fullscreen and standby, colours, network (Wi-Fi and Ethernet, see
  [Network settings](configuration.md#network-settings)), status bar, login, logs, visible macros, and the version with
  its updates. Presets are set in the [settings file](configuration.md#preset).

| ![System › Machine](screenshots/system.png)               | ![Klipper in shutdown](screenshots/klippy-shutdown.png)   |
| --------------------------------------------------------- | --------------------------------------------------------- |
| System › Machine: restarts, host and power devices        | When Klipper is shut down: restart it or the firmware     |
