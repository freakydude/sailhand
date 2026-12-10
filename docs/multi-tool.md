# Multi-tool printers (design)

Design since 2026-11-10, condensed 2026-12-06 into the current state: what is decided and built, why, the facts it
rests on, and what is open. Steps 1 to 3 and the screen packages D, D2, D7 and D8 are built, see
[Status](#status). Object and field names were read from the sources' code (main branches of 2026-11-10 and later),
see [What each source reports](#what-each-source-reports).

## Goal

A printer can bring more than one filament to the bed in many ways: a filament changer (MMU) in front of one
extruder, several extruders into one nozzle, two nozzles on one head, heads to swap (tool changer), nozzles
to swap under one fixed head (Bondtech INDX), several carriages (IDEX), and combinations of these. Sailhand shows and
controls all of them with **one model**: a tree that is assembled from what the detection finds. Screens, hints before
a print (`filament_match`) and commands work against the tree only and never ask which plugin is behind it.

Principles:

- **Every level is optional.** A level that the printer does not have is a pass-through: exactly one implicit node,
  never shown. A printer with one extruder and no MMU is a tree with one path and looks as it does today.
- **Every level can come in variants.** A head is fixed or swappable, a lane is a gate, an AFC lane, an extra
  extruder stepper or the direct feed. Variants are data on the node, not separate code paths in the UI.
- **Built from evidence.** Only what a source reports or the configuration states goes into the tree. Macros stay
  black boxes. Where a link cannot be detected, the tree leaves it open rather than guessing.
- **Built once, filled often.** The structure only changes with a Klipper restart, so it is assembled once at
  detection. Each status update only fills in the state (active, temperatures, spools) through indices prepared
  then.
- **Hand configuration last.** Sailhand settings or Sailhand macros that describe the machine are the last
  resort, or a way to individualise (experiments, new projects, special wishes); see
  [Overrides](#overrides-the-last-resort).

## The tree

From the bed inwards: a printer has carriages, a carriage holds heads, a head has nozzles, a nozzle is fed by lanes.

```mermaid
classDiagram
    direction LR
    class Machine {
        carriages
        tool_map: Tn → Lane
    }
    class Carriage {
        name
        mode: Primary | Copy | Mirror | Inactive
    }
    class Head {
        name
        kind: Fixed | Swappable
        state: Mounted | Docked | Unknown
    }
    class Nozzle {
        extruder: Klipper object name
        kind: Fixed | Swappable
        heater: read from its extruder
        active
    }
    class Lane {
        kind: Direct | Gate | AfcLane | Stepper
        unit: optional
        spool, colour, material
        active
    }
    class Unit {
        name
        source: Happy Hare | AFC
    }
    Machine *-- "1..*" Carriage
    Carriage *-- "1..*" Head
    Head *-- "1..*" Nozzle
    Nozzle *-- "1..*" Lane
    Lane --> "0..1" Unit : belongs to
```

| Level    | Several of them when                                                       | Pass-through otherwise |
| -------- | -------------------------------------------------------------------------- | ---------------------- |
| Carriage | `dual_carriage` (IDEX; with `generic_cartesian` also more than two)        | one carriage           |
| Head     | a tool changer: `toolchanger` + `tool <name>`, `ktc` + `ktc_tool <name>`, AFC with an `AFC_Toolchanger` unit | one fixed head |
| Nozzle   | more than one Klipper `extruder*` object (each has its own heater), or swappable nozzles under one extruder (INDX) | `extruder` |
| Lane     | a filament changer (Happy Hare gates, AFC lanes) or extra `extruder_stepper`s feeding one nozzle | the direct feed |

**Where the swap happens is a property, not a level.** A tool changer swaps whole heads, each with its own
extruder. Bondtech INDX keeps one fixed head with the only extruder (motor, induction heater, IR sensor) and swaps
passive tools under it, each just a nozzle with its own filament path: one Klipper `extruder`, several nozzles, one
lane each. A filament changer swaps lanes. So any level can be swappable (`Mounted`/`Docked`), and a nozzle is the
physical outlet: usually one per Klipper extruder, with INDX several sharing it, of which one is mounted.

**Why the unit is not a level.** A Happy Hare v4 unit feeds one extruder, but an AFC unit (a Box Turtle, say) can
spread its lanes over several extruders. So the unit is a label on the lane (for grouping on screen and for its own
state such as the buffer), not a node between nozzle and lane.

**The Klipper extruder is the joint.** Not the nozzle: with INDX several nozzles share one extruder. Heater and
temperature belong to the extruder, the nozzle refers to it. Every source names the Klipper extruder it means,
though not always in its status:

- the tool changer's `tool <name>` reports `extruder`;
- KTC's `ktc_tool <name>` reports `heater_names` (an extruder's heater carries the extruder's name);
- a Happy Hare v4 unit has `extruder_name` in its configuration (`mmu_unit <name>`), and Happy Hare creates one
  object `mmu_extruder <extruder name>` per extruder it feeds; its status only names the extruder of the selected
  unit;
- an AFC lane reports its `extruder` (an `AFC_extruder` section), whose configuration names the Klipper extruder
  (`extruder_name`, default its own name);
- an `extruder_stepper` reports `motion_queue`, the extruder it is synced to right now.

Klipper's extruder object name is therefore the key that joins the fragments of different sources into one tree.
Since the structure is built once from `printer.objects.list` and `configfile.settings`, links that only the
configuration holds are fine. The one link nothing reports is which nozzle sits on which IDEX carriage (see
[open questions](#open-questions)).

## Slicer tools are a map, not a level

`Tn` from the slicer is logical: it says which filament, not where it comes from. Each source that knows the answer
contributes a map `Tn → lane`:

| Setup                         | Map comes from                                                        |
| ----------------------------- | --------------------------------------------------------------------- |
| Happy Hare                    | the tool-to-gate map (`mmu.ttg_map`), gates numbered across all units |
| AFC                           | each lane's `map`: a list (`["T4"]`, several with multiple mapping, `[]` until `PREP`; `AFC_lane.py` L169-172, L2637 at main dd4adc8), on AFC before 2026-08-15 one text (`"T4"`); a tool changer's heads appear as lanes too |
| Tool changer without MMU      | the tool number of each head (`tool.tool_number`, KTC `ktc_tool.number`) → its one lane |
| INDX                          | `Tn` → passive tool n, each with its own lane                          |
| Several extruders, no changer | by convention `Tn` → `extruder`, `extruder1`, … in order (the macros `T0`… exist) |
| One extruder, no MMU          | `T0` → the only lane                                                   |

In the code `tool` already means `Tn` (`Lane::tool`, `ToolRequest::tool`); the physical tool is therefore called
**head** here, to keep the two apart.

Several sources can claim the same `Tn` (a tool changer numbers its heads, and a filament changer on one of them
maps tools to its gates). The deepest source that maps to a lane wins: the filament changer's map beats the tool
changer's numbers, which beat the convention. The code supports this: Happy Hare's `Tn` looks up `ttg_map`, selects
the gate and with it the unit, and never calls a tool changer or `ACTIVATE_EXTRUDER`; the swap of the head is left
to the user's macros. AFC's `Tn` picks the lane and, for a head, calls the tool changer itself.

## Active state

Each level has its own "active", read from the source that knows it:

- Carriage: the mode in `dual_carriage` (`carriage_0`/`carriage_1`, or `carriages` with `generic_cartesian`).
- Head: `toolchanger.tool` / `tool_number` (-1: none), KTC `ktc.active_tool_n` (-1 none, -2 unknown). AFC has no
  key for it; its loaded lane and `toolhead.extruder` say the same. Where tools have detection pins,
  `toolchanger.detected_tool` tells which head is really mounted.
- Nozzle: `toolhead.extruder`; with swappable nozzles under one extruder (INDX) the mounted one from the tool macro
  convention (`T<n>.active`).
- Lane: Happy Hare `mmu.gate`, AFC `AFC.current_load` (a lane name); with one lane, that lane.

The active path is the chain of active nodes. IDEX in copy or mirror mode is the one case with **two active
paths** at once; screens and hints must allow that (a list of active lanes, not one).

## Assembly

- Each source module contributes a **fragment** at detection: the nodes and links it knows, keyed by Klipper names
  (`klipper/`: nozzles, `extruder_stepper`s, carriages; `happy_hare/`: units and gates with their extruder;
  `afc/`: units, lanes, heads; `toolchanger/`, covers viesturz and KTC-easy: heads with their extruder).
- `domain/machine_tree.rs` joins the fragments: nodes that name the same extruder attach to it (one nozzle as a rule,
  several swappable nozzles with INDX), missing levels become pass-through nodes, the `Tn` map is chosen by the rule
  above. It knows no plugin, only fragments.
- The tree keeps, per node, where its state lives (object name and field), so filling it per update is a walk over
  prepared indices without searching by name.
- `domain/spools.rs` keeps `Lane` and gets its parent nozzle; `lanes()` is the lanes of the tree.
  `filament_match` compares `Tn` through the map; temperatures are compared at the extruder of the lane's nozzle.

## What each source reports

The fields a fragment needs; the full lists are in each project's `get_status()`.

| Source | Objects | Structure (read once) | State (per update) |
| --- | --- | --- | --- |
| Klipper | `toolhead`, `extruder*`, `extruder_stepper <name>`, `dual_carriage` | the extruders; the carriages | `toolhead.extruder`; per extruder `temperature`, `target`; `extruder_stepper.motion_queue`; carriage modes |
| Tool changer ([viesturz], [KTC-easy]) | `toolchanger`, `tool <name>` | `tool_names`, `tool_numbers`; per tool `tool_number`, `extruder`, `fan`, `gcode_*_offset` | `status` (`ready`, `changing`, `error`, …), `tool`, `tool_number`, `detected_tool`; viesturz only: per tool `detect_state` (`mounted`, `absent`, `unavailable`) and `heater` |
| KTC ([TypQxQ]) | `ktc`, `ktc_tool <name>`, `ktc_toolchanger <name>` | `tools`; per tool `number`, `heater_names`, `offset` | `active_tool`, `active_tool_n`, `state`; per tool `state`, `heater_state` |
| Happy Hare v4 | `mmu`, `mmu_machine`, `mmu_extruder <name>` | `mmu_machine.num_units`, `unit_<n>` with `name`, `first_gate`, `num_gates`, `display_name`; extruder per unit from `configfile` (`mmu_unit <name>`: `extruder_name`, default `extruder`) | `mmu.unit`, `tool`, `gate`, `ttg_map`, the `gate_*` arrays (across all units), `filament`, `print_state` |
| AFC | `AFC`, `AFC_lane <name>` / `AFC_stepper <name>`, `AFC_extruder <name>`, units such as `AFC_BoxTurtle <name>`, `AFC_Toolchanger <name>` | `AFC.lanes`; per lane `unit`, `extruder` (the `AFC_extruder`), `map` (a list of `T<n>`, one text before 2026-08-15); per `AFC_extruder` from `configfile` the Klipper extruder (`extruder_name`, default its own name) and `toolchanger_unit` (a head of AFC's tool changer) | `AFC.current_load`, `current_state`; per lane `status`, `tool_loaded`, `spool_id`, `color`, `material`; per `AFC_extruder` `lane_loaded`, `on_shuttle`, `status` |

Setups built from macros only (INDX under Klipper, IDEX, several extruders) often follow the convention that
Fluidd's tool buttons read: macros `T0` … `Tn` with the variables `active` and `color` (Fluidd
`ToolChangeCommands.vue`; Mainsail reads neither). INDX sets them from its own state (`save_variables`:
`active_tool`, offsets), see
[indx-tc-macros.cfg](https://github.com/BondtechAB/INDX/blob/main/macros/indx-tc-macros.cfg). For Sailhand this
is a convention source like `LOAD_FILAMENT`: what the macros report is shown, nothing more is assumed.

A spool per tool follows the convention of both clients: a variable `spool_id` on `gcode_macro T<n>` (Fluidd
`SpoolSelectionDialog.vue`, Mainsail `SpoolmanChangeSpoolDialog.vue`). Both assign it with
`SET_GCODE_VARIABLE MACRO=T<n> VARIABLE=spool_id VALUE=<id|None>` and, if the printer has `save_variables`, also
`SAVE_VARIABLE VARIABLE=t<n>__spool_id VALUE=<id>`; restoring it at start is up to the macros. Moonraker itself
knows only one active spool. Sailhand reads and assigns the variable the same way, so all clients agree; without
the variable a head has no spool of its own and the active head shows Moonraker's active spool.

| Source | Objects | Structure (read once) | State (per update) |
| --- | --- | --- | --- |
| Tool macro convention | `gcode_macro T<n>` | the macros `T0` … `Tn` | per macro `active` and `spool_id` if declared |

Notes:

- KTC-easy drops viesturz's per-tool `detect_state` and `heater`; both stay optional.
- An AFC lane reports an empty status until AFC has finished starting up.
- Happy Hare's `update_t_macros` writes `spool_id` and `color` to `gcode_macro T<n>` for the tools 0 up to the number
  of gates minus one (and removes `spool_id` when the gate is empty, has no spool or `t_macro_color` is `off`),
  without checking whether the macro is a head of a tool changer. If heads and Happy Hare tools share the names
  `T<n>`, the spool of a head can be overwritten. See [Spoolman](printer-setup.md#limits).
- Neither Happy Hare nor AFC was seen on a real printer with several units or heads; the fields above and the fake
  profiles `happy-hare-units`, `toolchanger-mmu`, `afc` and `afc-toolchanger` come from their sources (Happy Hare
  commit 7df830f, AFC-Klipper-Add-On commit 5ea84ea).
- No Klipper object reports the offsets of a second nozzle. Only the tool changers do (`gcode_*_offset`, KTC
  `offset`); for IDEX and two nozzles on a head they live in macros.

[viesturz]: https://github.com/viesturz/klipper-toolchanger
[KTC-easy]: https://github.com/jwellman80/klipper-toolchanger-easy
[TypQxQ]: https://github.com/TypQxQ/KTC

## Commands

The tree only says what is there; commands stay with the source that carries them out.

- **Select `Tn`**: always the `Tn` command. Happy Hare, AFC and the tool changers register it, and printers with
  several extruders define it as a macro. Sailhand never builds a tool change itself.
- **Lower-level actions** are offered only where a source supports them: select or load a gate (Happy Hare, AFC
  `CHANGE_TOOL LANE=`), pick up or drop a head (tool changer `SELECT_TOOL T=<n>` and `UNSELECT_TOOL`, the latter
  only if configured; KTC `KTC_T<n>`), set the carriage mode (`SET_DUAL_CARRIAGE`). Each one is a node action that
  the source provides, so the UI shows a button only on nodes that have one.
- What happens inside these commands (docking, offsets, purging, parking) is the macro's business and is not
  modelled.
- **A control exists only where its command does** (decided 2026-12-10). A missing capability hides the control; a
  control is disabled, with a short hint, only for a passing state (print running, cold nozzle, changer not ready,
  head docked).
- **How a command is known to exist:** a source's object stands for the commands that source registers itself (read
  in its code). A single command is looked up in `printer.gcode.help` only where a version or the configuration can
  take it away (`UNSELECT_TOOL` without `require_tool_present`, `AFC_UNSELECT_TOOL`, `AFC_RESET_MAPPING` with its
  older name). A macro by convention counts by its exact name in the object list. The help list is asked at `ready`;
  AFC registers its `T<n>` later, in its PREP.
- **Read in the sources (2026-12-10):**
  - AFC registers `AFC_RESET_MAPPING` at config load (AFC `9d18ca2` `AFC.py:374` → `AFC_spool.py:138`), so it is in the
    list asked at `ready`. On 2026-08-15 it replaced `RESET_AFC_MAPPING` (`CHANGELOG.md:339-340`); the old name is no
    alias. "Reset tools" is hidden when the list names neither. Without a list, Sailhand sends the current name.
  - Happy Hare does not register `T<n>` in its code. They are `gcode_macro T<n>` from the installed configuration
    (Happy Hare `c096ee2` `config/base/mmu_macro_vars.cfg:58-60`), and a user can remove them. So "Run T<n>" on the
    Tools tab of Happy Hare is shown only for a `T<n>` the list has.
  - viesturz registers `T<n>` itself for every head with a `tool_number` (`tool.py:150-163`; its `toolchanger.md`:
    "When set, creates the T<n> macro"), and that number is the one Sailhand shows. AFC creates `T<n>` from its tool
    map. Their "Run T<n>" and a pick-up through `T<n>` are not checked. Only a pick-up whose number comes from a
    Happy Hare tool map is checked.
  - The user documentation says nothing against these findings. It confirms `AFC_RESET_MAPPING RUNOUT=no` (AFC docs,
    "Lane mapping") and that `SAVE_GCODE_STATE` keeps M221 and the E position (Klipper G-Codes). The rest is
    documented only in the code.

## Overrides (the last resort)

When a link cannot be detected, or someone wants something special, two layers can help. Both are optional and
never needed for setups the detection covers:

1. **Settings in Sailhand's configuration file**: name the missing links (this nozzle sits on that carriage),
   give lanes or heads display names, hide a level. They change the tree after the build, before the UI sees it.
2. **Sailhand macros by convention**: if the printer defines, say, `SAILHAND_SELECT_TOOL` or
   `SAILHAND_PARK`, Sailhand calls them instead of the source's command, as it already does with
   `LOAD_FILAMENT` (`macro_conventions.rs`). That is the hook for experiments and new hardware that no source knows
   yet. Names and parameters to be defined once a real case needs them, together with what the macro leaves to read
   afterwards: without such a state the UI could only show that the command ran. They are an offer, never a
   requirement; a printer without them loses nothing the detection covers.

## Status

Built:

1. **Tree with today's setups** (Happy Hare, single spool): `domain/machine_tree.rs`, structure built at detection,
   state filled per update, `Lane` with its place in the tree, gates looked up by index.
2. **Tool changer** (viesturz and KTC-easy): heads with one lane each; Spoolman per head through `spool_id` on the
   tool macros (see above).
3. **Combinations**: AFC (with its tool changer unit) and Happy Hare v4 with several units; the unit as a label.
   Lanes of every source attach to the nozzle of their extruder, so a unit on the extruder of a head feeds that head.
   An AFC lane takes its spool through its tool (`SET_SPOOL_ID LANE=`) and counts as empty without filament.
Screens: packages D (D1, D3 to D6), D2, D7 and D8 below.

Open:

4. **IDEX**: carriages, copy and mirror as two active paths.
5. **Two nozzles on one head, several extruders into one nozzle**: rare, generic Klipper objects only.

Each step needs a matching profile in `fake-moonraker` (tool changer, AFC, IDEX) so that screens can be tested
without the hardware. Its objects, fields, commands and error texts come from the projects' sources, since there is
no hardware to compare with. Technical steps and new screens land separately, so each technical change can be tested
on its own first.

## Sensors, fans and drivers (decided 2026-11-11)

The tree answers where filament goes. Sensors, fans and drivers answer what a part measures or does; they stay out of
the tree. Every device exists once as a flat list entry under its Klipper object name (`heaters.rs`, `devices.rs`).
A device is tied to a tree node only where the printer states it; everything else belongs to the machine ("System").

| Device | Tie that is stated | Where it shows |
|---|---|---|
| Extruder heater and temperature | the extruder, which the nozzle names | nozzle |
| `heater_fan` | `heater` in `configfile.settings` (one name or a comma list; default `extruder`); read into `Fan::heaters` | nozzle of that extruder |
| Part fan of a tool | `tool.fan` of the tool changer plugins | head |
| Driver temperature (`tmc2240`, `tmc5262`) | section name equals the stepper (`tmc2240 extruder1`) | stepper, so its lane or extruder |
| MCU, chamber, housing, power supply, `controller_fan` | none | System |

- **No guesses.** A name like `hotend_fan` is no tie. A guess by name may come later as a second, clearly marked
  level for all facts of the app, not only for devices.
- **Drivers.** Only `tmc2240` and `tmc5262` have a temperature register; the other TMC drivers report `temperature`
  as always null and must not show up as a sensor without a value. `temperature` of those two is null before the
  first poll and after a communication error.
- **Combined sensors (to do).** A `temperature_sensor` with `sensor_type: temperature_combined` joins other sensors
  (`sensor_list`, mean, minimum or maximum). Only `configfile.settings` shows it; the object looks like any sensor.
  It is no measurement of its own: it must not report its sources a second time in System or in warnings, it is
  marked as combined and linked to its sources, and it gets no place from them (all sources on one head does not
  place the sensor). The sources can be combined sensors again, so resolving them must survive loops. `temperature_fan`
  and `heater_generic` can use the same sensor type, so detection sits in the shared part of `heaters.rs`. Verify
  against `klippy/extras/temperature_combined.py` before building.
- **MCU per device (later).** Pins carry the MCU as a prefix (`toolhead:PA3`), so "this heater, fan or stepper hangs
  on MCU X" is stated in `configfile.settings` (`heater_pin`, `sensor_pin`, `step_pin`, `cs_pin`, `uart_pin`, and
  `sensor_mcu` for `temperature_mcu`). That groups System by board without saying where a board sits: a MCU named
  `toolhead` is not proven to be on the head. Aliases and bus drivers (SPI, UART) make it more work than it looks,
  so it is its own step.
- **Operation.** Main page: only the essentials (active nozzle and bed temperature, part fan). Per head or nozzle: its
  stated devices. System: the rest, grouped by kind. A warning (a hot driver) is a hint at the device and, where the
  tie is stated, at its head; never a block.

## Functions that can be switched (draft 2026-12-02)

Besides what a part measures, some functions can be switched on and off while the printer runs. The same Klipper
object can mean different things: what "off" does depends on who owns the function, and the configuration states the
owner. The core models each such function once: the object, its owner, its purpose and, where there is one, its
switch (command, status field, effect). Whether the owner keeps a state over a restart is its own business: the UI
shows what the status reports. It shows where its owner shows it (the device
rules above). Read from the upstream repositories on 2026-12-02: Klipper `master` e6c3e65, Happy Hare `main` 8ca5987
(4.2.0), AFC `main` 5ea84ea, KTC-easy e881fe4, Moonraker `master` 73e8d79, Spoolman 0.27.1, moonraker-obico 3b0b6ca.

### Filament sensors: one object, three owners

All of them appear as `filament_switch_sensor <name>` or `filament_motion_sensor <name>` with `filament_detected`
and `enabled`, and all take `SET_FILAMENT_SENSOR SENSOR=<name> ENABLE=0|1`. Except: AFC renames a sensor to
`_filament_switch_sensor …` when `enable_sensors_in_gui` is off (`AFC_utils.py` L82-86); Happy Hare registers some
sensors not at all (buffer parts, NFC and touch endstops; `register=False`) and reports its active ones also in
`mmu.sensors` (`None` when switched off).

| Owner | Stated by | Effect of `ENABLE=0` | After a restart (background, not modelled) |
|---|---|---|---|
| Klipper | its own section in `configfile.settings` | `runout_gcode`, `insert_gcode` and the pause stop; `filament_detected` keeps updating (`filament_switch_sensor.py` L63-68) | on again (`sensor_enabled = True` at start) |
| Happy Hare | created by Happy Hare (`add_object`, no section); name in `mmu.sensors` or the load path naming | Happy Hare treats the sensor as absent (`check_sensor` → `None`), so loading and homing change | stays off: kept in `mmu_state_sensor_enabled`, also when switched from Mainsail (`mmu_sensor_utils.py` L304-309) |
| AFC | created by AFC (prep and load of a lane, `<hub>_Hub`, `<extruder>_tool_start`/`_tool_end`) | only the runout reaction stops; loading still reads the sensor (`AFC_lane.py` L1172, L1301) | starts from AFC's `enable_runout` |

The owner rule (own section means Klipper, none means a plugin) follows from the code; verify it read-only on a
printer before building. The purpose of a Klipper sensor is stated too: `pause_on_runout` or `runout_gcode` (runout),
`insert_gcode` (insert, such as automatic loading). Plugin sensors serve their load path (position, homing, runout,
sync feedback); the load path (`load_path.rs`) already places them.

**Where they show (built).** Klipper's own sensors: the card "Filament sensors" of the Extruder tab opens a dialog with
a switch per sensor; with several heads they are rows with switches on Changer › Sensors. Happy Hare's and AFC's
sensors: switched on Changer › Sensors, one card per place (toolhead, buffer, unit, gates or lanes; a gate's entry
and exit, AFC's prep and load side by side), also on a machine with an MMU alone. The gate dialog and the drawn load
path stay display only and show a switched-off sensor as off. The context tells the effect: a sensor in a plain list
stops reporting runout and insert; a point in the drawn load path is one the plugin does without. No text explains
it, and the state after a restart is simply what the status reports. Owner: a sensor with a section of its own in
`configfile.settings` is Klipper's, whatever its name; without one it belongs to the plugin.

Not checked: switching off both buffer switches of Happy Hare (`mmu_buffer.py` handles one switched-off side as
one-sided).

### Other switches

| Source | Function | Command | Status field | Sailhand |
|---|---|---|---|---|
| Klipper | filament width sensor (hall) | `ENABLE_`/`DISABLE_FILAMENT_WIDTH_SENSOR` | `is_active` (starts from `enable`, default off) | – |
| Klipper | filament width sensor (tsl1401cl) | same | none (no `get_status`) | – |
| Klipper | Z thermal adjust | `SET_Z_THERMAL_ADJUST ENABLE=` | `enabled` (on again after a restart) | – |
| Klipper | drift compensation of `temperature_probe` | `TEMPERATURE_PROBE_ENABLE PROBE=<name> ENABLE=` (on fails without a calibration) | `compensation_enabled` (0/1 or bool) | – |
| Klipper | output pins (`output_pin`, `pwm_tool`, `pwm_cycle_time`) | `SET_PIN PIN=<name> VALUE=<0..scale>`; digital pins take 0 or 1 | `value` (0 to 1) | – |
| Klipper | stepper motors | `SET_STEPPER_ENABLE`, `M84` | – | – |
| Happy Hare | the whole MMU | `MMU ENABLE=` (on again after a restart) | `mmu.enabled` | read |
| Happy Hare | endless spool | `MMU_ENDLESS_SPOOL ENABLE=` (kept) | `endless_spool_enabled` | yes |
| Happy Hare | FlowGuard | `MMU_FLOWGUARD ENABLE=` | `flowguard.enabled` | shown |
| Happy Hare | sync feedback of the active unit | `MMU_SYNC_FEEDBACK ENABLE=` | `sync_feedback_enabled` (`None` without a buffer) | MMU › Service |
| Happy Hare | MMU LEDs | `MMU_LED [UNIT=] ENABLE=` | `enabled` of `mmu_leds <unit>` (may be a string from the config) | – |
| Happy Hare | fan control | `MMU_FAN [UNIT=] ENABLE=` | `mmu.fans[i].enabled` | – |
| Happy Hare | NFC readers | `MMU_NFC [UNIT=] [SHARED=1\|GATE=] ENABLE=` | `mmu.nfc[i].shared.enabled`, `….gates[<gate>].enabled` | – |
| AFC | buffer | `ENABLE_BUFFER BUFFER= LANE=`, `DISABLE_BUFFER BUFFER=` | `enabled` of `AFC_buffer <name>` (AFC itself switches it with the lane) | – |
| AFC | eSpooler assist | `ENABLE_`/`DISABLE_ESPOOLER_ASSIST LANE=` | none (internal `enable_assist`) | – |
| AFC | quiet mode | `AFC_QUIET_MODE ENABLE=` | `AFC.quiet_mode`; also the virtual `filament_switch_sensor quiet_mode` | AFC › Service |
| AFC | virtual bypass (only without a hardware `bypass` sensor) | `SET_FILAMENT_SENSOR SENSOR=virtual_bypass ENABLE=`; AFC switches it off again while a lane is loaded | `AFC.bypass_state` (kept over a restart) | AFC › Service |
| Tool changer | crash detection | `START_`/`STOP_TOOL_PROBE_CRASH_DETECTION` | none (`crash_detection_active` is internal) | – |
| Tool changer | tool drop detection (usermod) | `TDD_START`/`TDD_STOP` | none (only in a fork, armed state internal) | – |
| Moonraker | power devices, WLED | `machine.device_power.on/off`, `machine.wled.on/off` | `locked_while_printing` per device | yes |
| Moonraker | job queue | `server.job_queue.pause/start` | `queue_state` (`ready`, `loading`, `starting`, `paused`) | – |

Checked on 2026-12-03 against the same commits; tool drop detection only in Contomo/klipper-toolchanger-hard 854e96b
(not found upstream). AFC's virtual switches `quiet_mode` and `virtual_bypass` (`AFC.py` L447-458, created as
`filament_switch_sensor` without a section of their own) are no sensors: both live on AFC › Service and leave the
sensor lists. A hardware `filament_switch_sensor bypass` stays a sensor.

**Read only, no switch.** Endstops and probes: `query_endstops.last_query` and `probe.last_query` fill only after
`QUERY_ENDSTOPS` and `QUERY_PROBE`, nothing is pushed; Happy Hare's selector and touch endstops are no objects. Fits a
"check sensors" view, not a switch. Moonraker `[sensor]` (measurements, for example over MQTT) and its `td1` component
(TD-1 colour and TD of loaded filament). Spoolman has no switches; a spool has `archived` and `location`, and since
0.27 a tag scan relay passes scans of readers (such as nfc2klipper) on to its clients; the reader list is not kept.
moonraker-obico identifies itself as agent `Obico`, registers the remote method `obico_remote_event` and keeps its
printer id in the database namespace `obico`; failure detection is set on the Obico server; nothing to switch locally
was found (`moonraker_conn.py`, `app.py`).

### Rules

- A switch only where the status reports its state; otherwise at most an action button (crash detection).
- No state of our own: Mainsail, macros and `PRINT_START` switch the same functions, and the status shows it at once.
- No lock while printing (Mainsail has none either); switching a sensor off mid-print is a normal case.
- The place tells the meaning, not a description: a switch carries the name of what it switches, nothing more. The
  owner's effect matters for the core (what to offer where), not as text on the screen.
- Feature request #249 (filament sensor switches) is covered by the package "sensors in the filament path": Klipper's
  own sensors and those of Happy Hare and AFC together.

### Where things live (decided 2026-12-02)

- **One home per thing, no duplicates.** A quick access (the light switch in the status bar) is a shortcut to the
  home, not a second home.
- **The purpose decides the home, where it is known.** Thermal holds what influences or reports temperature and
  cooling: temperature sensors, heaters, temperature fans, fans to switch or set. The light flyout holds the lights
  and LED effects. A light is an output with a known purpose, so it lives there and leaves any general list of
  outputs. The same goes for every device we know more about than "output" or "sensor".
- **Filament sensors live where they sit physically**, in the tree and its load path, and can be switched there.
  ERCF with one head under Happy Hare v4: `mmu_entry_N` (pre-gate) and `mmu_exit_N` at their lane, the shared exit
  (`mmu_shared_exit`) and the encoder once at the unit, the sync feedback sensors once in its bowden (`BufferSide` in
  `load_path.rs`), `extruder` (before the gears) and `toolhead` (after them) at the head. AFC alike: prep and load at
  the lane, the hub at the unit, `tool_start` and `tool_end` at the head. Klipper's own sensors state no place:
  Filament/Extruder with one head, the Sensors tab of the Changer page with several.
- **System › Machine is the catch-all**, for what has no better home (power devices, output pins of unknown purpose,
  sensors tied to nothing). Question each entry there again whenever we learn more about it.
- **App settings** (full screen, screen on, shown macros) are no printer functions and stay in Settings.

## Screens

Content area right of the navigation: about 724 x 436 px. A printer with one nozzle and no head level looks exactly as
today; everything below appears only when the tree has more than one head or more than one unit. Each screen package
is labelled D1 to D8 (D1 to D6 are package D); code comments cite these labels.

### Facts the screens rely on

Read from the sources' code on 2026-11-11 (viesturz `klipper/extras/toolchanger.py`, `tool.py`; KTC-easy
jwellman80/klipper-toolchanger-easy; AFCProject/AFC-Klipper-Add-On `AFC.py`, `AFC_Toolchanger.py`, `AFC_unit.py`;
Happy Hare v4 `mmu_unit.py`, `mmu_controller.py`; Klipper `extruder.py`, `heaters.py`):

- **Mounted head.** `toolchanger.tool_number` (-1: none) says which head the changer selected. Where detection pins
  exist (`has_detection`), `detected_tool_number` says which head is really on the carriage (-1 with none or more
  than one). viesturz also reports `detect_state` per tool (`"unavailable"`, `"absent"`, `"mounted"`); KTC-easy has
  no `detect_state` on the tool (and uses integers internally), so the screens read only the two numbers on
  `toolchanger`. AFC's own changer: `AFC_extruder.on_shuttle`.
- **Changer state.** `toolchanger.status`: `uninitialized`, `initializing`, `ready`, `changing`, `error`. A tool
  change needs `ready`. `INITIALIZE_TOOLCHANGER` initialises, with `RECOVER=1` after an error it also restores the
  position. The error text is not in the status (only in the console).
- **Commands.** `T<n>` exists on every changer (registered by viesturz unless a macro of that name exists, by AFC,
  by Happy Hare). `SELECT_TOOL TOOL=<object name>` picks up a head; `UNSELECT_TOOL` exists only when
  `require_tool_present` is off, so it is offered only if `gcode.help` lists it. AFC's changer: `AFC_SELECT_TOOL
  TOOL=` (swaps through a lane) and `AFC_UNSELECT_TOOL`.
- **Names.** A viesturz tool has only its object name (`tool T0` → shown as `T0`; it may be `tool left`). Happy Hare
  v4 gives each unit a `display_name` (default: the vendor) and the selected unit in `mmu.unit`. An AFC unit has no
  name field; its name is the object suffix (`AFC_BoxTurtle Turtle_1` → `Turtle_1`).
- **Initialising (`initialize_on`, viesturz at 94756df).** The status is `uninitialized` after every connect and after
  every rejected G-code command (`gcode:command_error` resets it and drops the active tool, `toolchanger.py` Z.219-223).
  `initialize_on` (`configfile.settings.toolchanger`, default `first-use`) says what follows: `first-use`:
  `select_tool` initialises first, so a change from `uninitialized` just works (Z.406-411); `home`: the first
  homing initialises (Z.210-212); `manual`: only `INITIALIZE_TOOLCHANGER`. A change at any other status than `ready`
  fails with `Cannot select tool, toolchanger status is <status>, reason: <error_message>`.
- **Errors.** `error` comes only from `process_error` (Z.475-503), for example the detection not matching after a change
  (`Expected tool tool T1 but active is None`), and then runs `error_gcode` (the example config: `PAUSE`). The error text
  is not in the status. The plugin recommends pausing and `INITIALIZE_TOOLCHANGER` in the resume macro
  (`toolchanger.md`), and checks no print state: head actions are for a paused print too.
- **One number per head.** `tool_number` of a `[tool]` is a scalar (`tool.py` Z.60); a duplicate is a config error. So
  `T<n>` names a head unambiguously, the section name is only a second line. AFC's heads take the number from the first
  tool of their lane's `map`.
- **One bypass per machine.** Happy Hare reports `has_bypass` per unit (`mmu_machine.unit_<n>`), and only one unit may
  have it (`mmu_machine.py` `unit_with_bypass`).
- **Heating a nozzle that is not active.** `SET_HEATER_TEMPERATURE HEATER=extruder1 TARGET=…` (or `M104 T1 S…`,
  which does not change the active extruder).

### D1 Filament page: tabs and the hint line (decided 2026-11-11; in part superseded by D7 and D8)

D1's idea was a selector per level above today's view of the chosen path; D7 (2026-11-12) turned the head row into a chip with a
picker and D8 (2026-12-06) dropped both for the lists of D8 below. What stays from D1:

- A tab exists only where it has content; a level with one node shows no selector; one head and one lane look exactly
  as today.
- **Hint line** (in the tab row, `ChangerHint` in `changer-hint.slint`), only on deviation, with the one button that
  helps: `uninitialized` → "Not initialized" (info) + "Initialize", only where a change would fail (`initialize_on`
  is not `first-use`; with `first-use` the next selection initialises by itself and nothing is said); `error` → "Tool
  changer error, see console" (danger) + "Recover" (`INITIALIZE_TOOLCHANGER RECOVER=1`, with confirmation); selected ≠
  detected → "T1 selected, T2 detected" (warning), no button; for AFC "AFC error" + "Clear error". The buttons send the
  same intents as Changer › Service.
- Head actions (Select, Pick up, Drop, Initialize, Recover) are disabled while a print runs (the page is locked then
  anyway), not while it is paused (error recovery happens there, see the facts), and while the changer is not `ready`
  (or `uninitialized` with `first-use`), with the reason as hint.
- Every screen outside Changer › Heads (status bar, Thermal "Extruder1 T1", "Spool for T1", "T1 is not mounted",
  "Select T1") names a head by `T<n>` only; the section name appears only on its own row, small and muted, and only
  where it is not `T<n>` itself. A head without a number shows its name instead.
- The spool card's ◎ opens the picker for the head's `T<n>` macro (D5). Heating a parked head: Thermal. No overview of
  all heads at once on the Filament page: temperatures of all heads are on Thermal, the spools per tool on the print
  page.

Rejected: a tab "Heads" beside Gates and Extruder (heads as one more topic instead of a level), a strip of heads above
the Extruder view, a head dialog.

### D2 Units, lanes and the load path (package D2, 2026-11-11)

Same hardware, same screen: a BoxTurtle under Happy Hare and under AFC is one unit with a drive per lane, a hub and a
buffer, and looks the same. The sources differ in names, not in what they measure.

**Facts the model relies on.** Measuring points from the spool to the nozzle (read from the source on 2026-11-11:
Happy Hare `main` 4.2.0, AFC of 2026-08):

| Point | Happy Hare | AFC |
| --- | --- | --- |
| Entry (spool → lane) | `mmu_entry_<gate>` | `<lane>_prep`, `AFC_lane.prep` |
| Lane exit | `mmu_exit_<gate>` | `<lane>_load`, `AFC_lane.load` |
| Hub | `[<unit>:]mmu_shared_exit` | `<hub>_Hub`, `AFC_hub.state` (none with `hub: direct`) |
| Buffer | `[<buffer>:]filament_tension` / `filament_compression`, `<buffer>:filament_proportional` | `<buffer>_expanded` / `_compressed`, `AFC_buffer.state` |
| Extruder entry | `[<toolhead>:]extruder` | `<extruder>_tool_start`, `AFC_extruder.tool_start_status` |
| After the extruder gears | `[<toolhead>:]toolhead` | `<extruder>_tool_end`, `AFC_extruder.tool_end_status` |
| Encoder | `[<encoder>:]encoder` | – |

- Every point is optional in both. A point that is not fitted is not drawn.
- **Ties are stated.** AFC names the effective `unit`, `hub`, `buffer` and `extruder` in every lane's status, and the
  extruder sensors sit on the `AFC_extruder`. Happy Hare names the owner as the prefix of the sensor object (unit,
  buffer, encoder or toolhead, dropped with a single unit), and the unit names its `toolhead`, `buffer`, `encoder`
  and `extruder_name` in `configfile.config`. So every MMU or AFC sensor belongs to exactly one unit, lane or head.
- **Position.** Happy Hare reports the position of the loaded filament along the path (`filament_pos`, eleven
  steps). AFC reports it coarser per lane: at the hub (`loaded_to_hub`), in the tool (`tool_loaded`), plus the lane
  `status` while it moves. The card shows what the source says, no interpolation for AFC.
- **Buffer direction.** AFC's sensor objects say `expanded` (state `Advancing`) and `compressed` (`Trailing`); they
  map to Happy Hare's tension and compression.

**Model in the core.**

Types: `Unit` (name, source, lanes, hub, buffer, encoder), `Lane` with entry and exit points, a head path per
extruder (extruder entry, after gears), `LoadPath` (the chain for one lane with the position on it and the
direction) and `Point` (`Free | Triggered | Disabled`).

- `domain/load_path.rs` builds the chain for a lane from the tree: lane → unit → head. Both sources fill the same
  structs; the UI draws one card. `LoadPath::parts` lists what is drawn in the order the filament passes it (fitted
  sensors, hub, encoder, buffer, gears, nozzle, and one stretch of tube between two points with its fill), so the UI
  holds no rule about positions.
- Sensors owned by the filament changer leave the printer's sensor list. What is left (a runout sensor of the
  printer) belongs to the machine.
- Lane actions are one set of intents that the core resolves per source, like the existing commands:

| Intent | Happy Hare | AFC |
|---|---|---|
| Load lane | `MMU_SELECT GATE=` + `MMU_LOAD` | `CHANGE_TOOL LANE=` |
| Unload | `MMU_UNLOAD` | `TOOL_UNLOAD LANE=` |
| Eject lane (not while printing) | `MMU_EJECT GATE=` | `LANE_UNLOAD LANE=` |
| Assign spool | `MMU_GATE_MAP GATE= SPOOLID=` | `SET_SPOOL_ID LANE= SPOOL_ID=` |
| Material, colour | `MMU_GATE_MAP GATE= MATERIAL= COLOR=` | `SET_MATERIAL LANE= MATERIAL=`, `SET_COLOR LANE= COLOR=` |

**Screens.**

- **Gates tab with AFC** (decided 2026-11-11): lanes as tiles, one page per unit (D6), the same tile and dialog as a
  Happy Hare gate with all intents above (Load, Unload, Eject, spool, material and colour). Happy Hare-only rows
  (tool map, EndlessSpool, Check gate, Preload) are not shown for AFC.
- **Load path card** (decided 2026-11-11): below the tiles, the chain of the lane whose tile was tapped last, through
  its unit to its head; until a tile is tapped, the loaded lane. A lane that is not loaded shows its own points
  (entry, exit) and the shared ones (hub, buffer, head) as they are, with no filament drawn past its exit. Rejected:
  always the loaded lane (hides the sensors of the other lanes).
- **Head tab** (Filament): the head's part of the chain (extruder entry, after gears, nozzle) instead of all filament
  sensors of the machine.
- **Machine sensors** (no tie, decided 2026-11-11): with several heads on Changer › Sensors (first decided as System
  only); with one head on the Extruder view. Rejected: on every head's view as "Printer" (repeats per head, ties
  nothing).
- **Happy Hare without a gate** (after a restart, before homing; decided 2026-11-11): the card shows what Happy Hare
  still reports in `mmu.sensors` (hub, extruder entry, after the gears), labelled "No gate", with no lane of its own.
  The filament is drawn only past the hub, since the lane it came from is not known.
- **Dark filament** (decided 2026-11-11): a colour field whose colours are all too dark to stand out from the dark
  surfaces (relative luminance under 0.2, below 3:1 to `surface-raised`, WCAG 1.4.11) gets a light frame
  (`Theme.muted`) instead of the grey one. It lives in `FilamentSwatch`, so card, tiles and spool strip agree.

**Tool map and service of AFC** (decided 2026-11-11, after D2; core, commands and screens done with D7). Read from AFC
`main` on 2026-11-11:

| Command | What it does | Moves | In a print |
| --- | --- | --- | --- |
| `SET_MAP LANE= MAP=T<n>` | swaps: the lane gets `T<n>`, the lane that had it gets the lane's old tool (`AFC_spool.py` L147-185) | no | allowed (AFC uses it on a runout) |
| `AFC_RESET_MAPPING RUNOUT=no` | the map of the configuration; `RUNOUT=no` keeps the runout lanes (L1893-1910 at main dd4adc8). Renamed 2026-08-15; sent where `printer.gcode.help` lists it, else the old `RESET_AFC_MAPPING` | no | allowed |
| `RESET_FAILURE` | clears `error_state`, AFC idle; no resume (`AFC_error.py` L172-195) | no | allowed |
| `AFC_LANE_RESET LANE=` | pulls the lane's filament back until the hub is clear (`AFC_functions.py` L1640-1750) | yes | not refused by AFC; refused here |

- **Scope:** the Tools tab maps tools to lanes for both sources through one intent (`MapToolToLane`, `ResetToolMap`;
  Happy Hare: `MMU_TTG_MAP`, AFC: `SET_MAP`, `AFC_RESET_MAPPING RUNOUT=no`, older `RESET_AFC_MAPPING`). Service of
  AFC: "Clear error" (`AfcResetFailure`) while `AFC.error_state` is set, and per lane "Back to hub" (`AfcResetLane`),
  not while printing. The button is also disabled while a lane is loaded in the head. That is a deliberate exception to "hints,
  not locks": AFC prints "unload or check sensor before resetting lane" but lacks the `return`
  (`AFC_functions.py` L1690-1692 at 5ea84ea) and pulls the filament anyway. We treat it as an AFC bug, not as behaviour
  to build on; marked `AFC-BUG-WORKAROUND` in the core, to be removed when AFC fixes it
  (AFCProject/AFC-Klipper-Add-On#903).
- **Left out:** `AFC_RESET` (only opens a Mainsail prompt with `AFC_LANE_RESET` per lane), `AFC_RECOVER_LANE`,
  `SET_LANE_LOADED`, `UNSET_LANE_LOADED`, `AFC_CALIBRATION` (their names depend on `show_macros`, and they are last
  resorts: the console is the way), runout lanes (`SET_RUNOUT`), buffer settings, tests, statistics, encoder details.

### D3 Status bar: the nozzle of the selected head (decided 2026-11-11: A)

| Variant | Normal | No head selected |
| --- | --- | --- |
| **A (chosen)** | `T1 ▽ 190°/190°`: head label (`T<n>`) before the nozzle icon, at most 56 px, elided | `▽ No head` |
| B | `▽ 190°/190°` of the selected head, no name | `▽ –` |
| C | as today, always `extruder` | as today |

A has a place for IDEX later (`T0 190° · T1 190°`). Tap opens Thermal as today. The nozzle is the selected head's
(`tool_number`). Without swappable heads the status bar uses `toolhead.extruder` and looks unchanged (implemented
2026-12-06 in `MachineTree::selected_extruder`).

### D4 Presets and the spool in use heat the selected head (core rule)

- `ApplyPreset` targets the nozzle of the selected head instead of the fixed `extruder`; the rule lives in
  `commands/resolve/heating.rs`. Without swappable heads it uses `toolhead.extruder` (implemented 2026-12-06 in
  `MachineTree::selected_extruder`). The spool button at the top of the presets heats with the spool of that head.
- **No head selected (decided 2026-11-11: a):** only the bed heats and an info message says "No head selected,
  nozzle not heated". Rejected: all nozzles heat; presets disabled.
- Heating a parked head goes through its Thermal row; no tappable spool hint in the Thermal rows (it would be smaller
  than `Theme.touch`).

### D5 Names on existing screens

- **Thermal:** nozzle rows in head order before the bed, their Klipper name with the head: "Extruder T0",
  "Extruder1 T1". Without heads unchanged. Heaters, sensors and fans keep their Klipper names, only made readable.
- **Spool picker title:** gate → "Spool for gate 5" (as today); AFC lane → "Spool for lane2"; `T<n>` macro of a head
  → "Spool for T1"; one nozzle → "Spool in use" (as today).

### D6 Units as groups in the gate view

Happy Hare v4 units (`display_name`) and AFC units (object suffix). The gate tiles keep their five-per-page pager.

**One page per unit (decided 2026-11-11).** Pages break at unit boundaries (a unit with 9 gates gets two pages); a
caption line above the tiles names the unit, its head when it sits on one, and the page within the unit. The tab
opens on the unit of the loaded gate (`mmu.unit`, AFC: the unit of `current_load`). A unit's bypass (`has_bypass`)
is its last tile (it follows the unit that reports it, whichever head that is on; without unit information it is the
last unit's).

Rejected: unit chips above the tiles (one more row), the unit name only in the tile (no visible boundary).

Not in package D: tool offsets and their calibration, part fans per head beyond the Thermal fan row, IDEX and the
stages after it, an overview of heads on the print page. README wording about tool changers and AFC: Frank decides.

### D7 Changer page (decided 2026-11-12, package D7)

Built D1 showed the Filament page at its fullest (tool changer with an MMU per head): a row of heads with the
machine tabs, a second row of path tabs, then the gates, about 100 px of 436 px for selectors. The cause was two kinds
of content on one page, and levels of the tree stacked as rows. D7 moved the machine content to its own page; D8 later
replaced its head chip and picker.

- **Filament is the path of one head**, the everyday work: what sits where, load, unload, extrude. One tab row at
  most.
- **Changer is the machine**: the filament or tool changer as a whole, its map, its service and its untied sensors.
  Configuration and diagnosis sit one level below operation (overview → operation → detail → diagnosis).
- **Per-object actions on the object, machine actions on the machine.** A head's actions (Select, Pick up, Drop)
  live with the head; the changer's (Initialize, Recover, Home, Clear error) live on Changer. A hint line on
  Filament brings the one button that helps when something deviates (D1).
- Everything appears only where it has content: a printer with one head and one lane looks exactly as today, the
  Changer entry exists only when at least one of its tabs has content.
- **Navigation:** Print, Motion, Thermal, Filament, **Changer**, System. The entries stretch; six leave about 62 px
  each, above `Theme.touch`. "Changer" covers Happy Hare, AFC and tool changers alike; "MMU" and "Tools" each fit only
  a part. `Page.changer` in `Navigation`, the item in `chrome.slint` under the same `enabled` rule as Filament.
- **Home of the MMU** (bottom right of Gates): accent only while `mmu.is_homed` is false, otherwise a normal button.
  Accent marks the main action; a homed MMU has none there.
- Gate tiles have their full height (no compact variant). `FilamentTab` has `gates` and `extruder` only (the head tab,
  see D8).
- The dot on Sensors (a switched-on sensor without filament, rule `enabled && !detected`) also shows on the Changer
  entry of the navigation, small, top right, like the unread-error counter; it is the only way a runout on an untied
  sensor reaches the eye without opening the page.
- During a print the Changer page stays reachable (Tools and the AFC map are allowed while printing); the commands
  that move keep today's locks.
- Two tabs named "Sensors" exist (Thermal: temperature sensors; Changer: filament sensors). Kept: different parents
  make them unambiguous, and "Filament sensors" does not fit the tab. Rename to "Filament" only if it confuses in use.
- **IDEX modes on Motion, not Changer** (package C): copy, mirror and single carriage are kinematics
  (`dual_carriage`), not a tool change. A card or tab beside Calibrate; Changer keeps its meaning (D8 says to weigh
  this again).
- **Tune Basics = Z offset, speed factor, flow factor; Expert = pressure advance, smooth time, velocities and the
  rest.** Basics fills the page that is half empty today, Expert scrolls less. The part fan is not on Tune: Tune is a
  tab of the Motion page, and the fan of the mounted head is the first row of Thermal › Fans (tie `tool.fan` as decided
  under "Sensors, fans and drivers", read in `sources/toolchanger.rs` into the head in the tree; no guess: a head that
  states no fan shows none; only without a head level is `fan` the fan).
- `print-prepared`: the tap on a tool chip opens Changer › Tools with the dialog.
- `voron` and `basic` profiles stay pixel-identical on Filament and show no Changer entry.

Changer tabs as `TabBar`, in this order, each only with content; the page as a whole only with at least one tab:

| Tab | Content | Exists when |
|---|---|---|
| **Heads** | added by D8, see there | more than one head |
| **Tools** | `T<n>` → lane map, EndlessSpool, Reset (`MapToolToLane`, `ResetToolMap`) | Happy Hare, or AFC (`SET_MAP` exists per lane, also for AFC's own changer: `AFC_spool.py` L54-59); not for a tool changer alone (`T<n>` is the head, nothing to change) |
| **Service** | Happy Hare: Home, Motors off, Recover, Unlock, …. AFC: state card with "Clear error" while `error_state`, and "Back to hub" per lane, locked while a lane is loaded in the head ("Unload lane2 first") and offered only for lanes with filament at the load switch and with a hub (`AFC_functions.py` L1685-1692, AFC-Klipper-Add-On 5ea84ea); the Filament page shows "AFC error" with "Clear error" in the tab row. Tool changer: one state card (`status`, `initialize_on`, selected and detected head) with Initialize (`INITIALIZE_TOOLCHANGER`) and Recover (`INITIALIZE_TOOLCHANGER RECOVER=1`, confirmation). Several changers: one card each, in the order MMU, tool changer. The state card comes first, then the commands, so the reason for a disabled command is visible above it | any changer |
| **Sensors** | the filament sensors with the warning dot on the tab | untied filament sensors on a printer with several heads |

**Deviations from the draft** (found while building D7; the code is the truth where it differs):

- Picker buttons were normal buttons, not accent buttons (the picker is gone, D8; its rows are now on Changer ›
  Heads).
- "selected" means mounted without detection (`mounted` and not `detected`); "mounted" needs a detected head.
- The Changer entry is `enabled: Printer.ready`, like Thermal.
- The warning dot on the Changer entry shows only where the Sensors tab exists (`has-changer-sensors`).
- Thermal › Fans lists the part fan of the mounted head first (`selected_part_fan` and `fans_part_fan_first` in
  `crates/app/src/items.rs`).

**Rejected:**

- Keeping the head row and moving only the machine tabs: saves one tab, not the row that costs the space.
- A tree rail at the left: takes the width the gate tiles need and grows again with IDEX.
- The path strip as navigation (tap "Nozzle" for the extruder view): hides Extrude/Retract behind a small symbol;
  possible later on top of D7.
- Machine tabs under System: System is the host; the changer is printer hardware, and the entry hides itself where
  there is none.

(Supersedes D1's head tab row and head view with Initialize/Recover, and D2's Sensors tab on the Filament page, which
moved to Changer, 2026-11-12.)

### D8 Heads, lanes and tools on screen (decided 2026-12-06, package D8)

The first user with a tool changer alone (no MMU, no AFC; discussion #197) looked for the head change on the Changer
page and found only a state card with Initialize and Recover. The change lived in D7's head picker on the Filament
page, an overlay that also chose which head the page showed and looked like nothing else in the app. D8 draws the line
along the three terms of the tree and drops the chip and the picker (supersedes D7's head chip and head picker, its
rule "viewing a head never moves the printer", `Navigation.filament-head`, the Filament tab "Extruder" and the
per-head filter of Gates, 2026-12-06).

**Terms.**

- **Head**: the physical carrier with its nozzle; mounted or docked, picked up or dropped. "Head"/"Heads" on screen
  and `head` in the code. Where the nozzle is what gets swapped (INDX, also several INDX heads) the same rules apply to
  **Nozzle**/"Nozzles": the swapped level names the tab.
- **Lane**: one filament path into a nozzle; loaded, unloaded, given a spool. On screen the word of the source: "Gate"
  with Happy Hare, "Lane" with AFC; where a printer mixes kinds, "Lane" wins. `lane` in the code.
- **Tool** `T<n>`: the slicer's number, a reference to a lane (and with it a head), not a thing. It appears only where
  the slicer's numbering matters:
  1. Changer › Tools, the map, and only where the map can be changed (Happy Hare TTG, AFC `SET_MAP`);
  2. print preparation and the running print (the file's tools, the active tool);
  3. as a name where an object is called so (`[tool T0]` of a tool changer: that is the head's name);
  4. on a lane tile as a muted reference "→ T2" (the map read backwards), never styled like a name.

  Not in: head rows (other than as their name), the filament path, the spool of a lane, EndlessSpool groups (groups of
  lanes), Service, the status bar (it shows the mounted head, unchanged).

**Filament page: all lanes, the path of what is mounted.** The first tab shows every lane of the machine; the head tab
always shows what is mounted. No chip, no picker, no "viewed head" that differs from the mounted one.

- **First tab**: the lanes of every unit and head as tiles, grouped as pages (D6): "ERCF · on T0", "Tradrack · on
  T1", "Direct" for heads without a unit. Its label says what the tiles are: "Gates" (Happy Hare only), "Lanes" (AFC,
  or kinds mixed), "Spools" (direct feeds only: a tool changer alone, several fixed extruders). Exists with more than
  one lane in the machine.
- **Head tab** (was "Extruder"; that word also names the gears in the filament path): nozzle, spool strip, extrude
  and retract, the filament path of the mounted head. Label "Head" with one head, else the mounted head's name ("T1"),
  so the tab itself tells what is mounted. One tab per mounted head: IDEX in copy or mirror has two
  (`[Lanes] [T0] [T1]`). With no head mounted the tab is "Head" with an empty state: "No head mounted" and a button
  to Changer › Heads.
- **Lane of a docked head**: what does not need the nozzle stays (spool, availability, check gate); what needs it
  (load into the nozzle, extrude) is disabled with the hint "T1 is not mounted" and a button "Pick up T1", the same
  intent as on Changer › Heads (a shortcut, not a second home). The core decides the lock.
- The hint line of D1 stays ("Not initialized", "Tool changer error", "T1 selected, T2 detected", "AFC error").

**Changer page: Heads.** Tabs in this order, each only with content: **Heads**, Tools, Service, Sensors.

- **Heads** exists with more than one head (the swapped level; INDX: "Nozzles", grouped per head; IDEX: grouped per
  carriage; D7 placed the modes on Motion, to be weighed again now that the mounted heads decide the head tabs). One
  row per head, styled as the rows of Tools: colour edge of its spool (display only, the spool lives on the lane),
  name, nozzle temperature, state ("mounted" with success icon only with detection, "selected", docked shows
  nothing), one button: Select (`T<n>` of a head with one lane) / Pick up (`SELECT_TOOL TOOL=<object>` where the head
  has several `T<n>`) / Drop on the mounted head (`UNSELECT_TOOL`; AFC `AFC_UNSELECT_TOOL`, only if `gcode.help`
  lists it and the heads come from AFC); none where the command does not exist (AFC's changer has no bare pick-up).
  The locks are those of D1 (print, changer not `ready`). IDEX later: group captions per carriage ("Left carriage",
  "Right carriage" from `dual_carriage`), two heads mounted at once in copy and mirror. Tapping a row opens the head's
  detail later (temperatures, KTC active and standby, offsets read-only); the first step has only the rows.
- **Tools** as D7; with several heads each row also names the head the lane leads to. Its dialog has "Run T3" (the
  printer's own `T3`: head change, gate, load, whatever the macros do): the one place where one picks a tool in the
  slicer's sense. A tool changer alone has no Tools tab: its map is fixed (`T<n>` = head).

**Combinations.**

| Setup | Filament | Changer |
| --- | --- | --- |
| one head, one lane | no tabs (unchanged) | none |
| Happy Hare | Gates, Head | Tools, Service, Sensors |
| AFC | Lanes, Head | Tools, Service, Sensors |
| tool changer | Spools, T1 | Heads, Service, (Sensors) |
| tool changer + Happy Hare per head | Gates (pages per unit), T1 | Heads, Tools, Service, Sensors |
| tool changer + AFC | Lanes (a box may feed several heads), T1 | Heads, Tools, Service, Sensors |
| tool changer, Happy Hare on one head | Lanes ("ERCF · on T0", "Direct"), T1 | Heads, Tools (direct heads as fixed rows), Service, Sensors |
| IDEX | Lanes, T0, T1 (both while copy/mirror) | Heads per carriage, … |
| INDX | Lanes, Nozzle | Nozzles, … |

**Loading into a docked head** (decided 2026-12-10, package 6c; plan in the project notes). Each source decides,
in the order Happy Hare, AFC, then viesturz/KTC-easy. Where a source has no way, the control is hidden.

- **Happy Hare: not offered.** Happy Hare never changes heads. It does load a unit whose extruder is not the active
  one, and heats that unit's extruder (Happy Hare `c096ee2` `mmu_controller.py:3186-3205`). But its cold-extrusion
  check and its stepper lock use the active extruder (`mmu_controller.py:576`, `mmu_filament_movement.py:1792, 3231,
  3323`). Nothing shows that such a load is safe. A gate of a docked head keeps "T1 is not mounted" and "Pick up T1".
- **AFC with its own tool changer: AFC's way, which picks the head up.** `TOOL_LOAD` and `CHANGE_TOOL` swap to the
  lane's head first (AFC `9d18ca2` `AFC.py:1764-1766` → `AFC_Toolchanger.py:204-272`, `SELECT_TOOL` or
  `custom_tool_swap`). Then they heat the lane's own extruder and load. The head that was mounted is docked with its
  filament left in (`AFC.py:2261-2301`), and `TOOL_LOAD` refuses only a lane that is already loaded. AFC never loads
  into a head in its dock. So "Load" on such a lane is enabled and sends the same `CHANGE_TOOL LANE=` as on the
  mounted head; AFC fetches the head. The line "T1 is not mounted" stays as information. Unload stays disabled while
  the head is docked.
- **viesturz and KTC-easy: Sailhand's own sequence** for the direct feed of a docked head. Neither plugin has a load
  command per head, and the load macros work on the active extruder and park or purge. So the lane dialog of a
  docked head offers what the head tab offers for the mounted one: the nozzle temperature with heat and off, and
  "Extrude" and "Retract" with the shared length and speed. Load and Unload stay disabled there. The extrusion is
  one script:

  ```
  SAVE_GCODE_STATE NAME=sailhand_other_extruder
  ACTIVATE_EXTRUDER EXTRUDER=<extruder of the docked head>
  M83
  G1 E<length> F<speed>
  ACTIVATE_EXTRUDER EXTRUDER=<active extruder, toolhead.extruder>
  RESTORE_GCODE_STATE NAME=sailhand_other_extruder
  ```

  In the code: `Command::ExtrudeDockedHead` (`commands/resolve/docked_head.rs`), the capability
  `heads::docked_extrude`, the command list check for `ACTIVATE_EXTRUDER`, and `heads::load_waits_for_head` for the
  AFC case.

  - The head does not move; only the extruder motor of the docked head turns.
  - The plugin does not react to the manual switch: there is no handler for `extruder:activate_extruder` (viesturz
    `94756dfd` `toolchanger.py:46, 154-160`). The next `SELECT_TOOL` sets the extruder again in `Tool.activate()`
    (`tool.py:165-179`).
  - `ACTIVATE_EXTRUDER` resets the E base and the extrusion factor (M221) to 100 % (Klipper `716ec7c2`
    `gcode_move.py:75-78`). `RESTORE_GCODE_STATE` brings both back.
  - Heating does not block: `SET_HEATER_TEMPERATURE HEATER=<extruder> TARGET=`, at the temperature a lane of that
    head would use. `M104`/`M109 T<n>` would heat without switching too (`extruder.py:260-276`).
  - Before sending, the core refuses for every condition below; Klipper's limits apply as they are, without
    tolerances:
    - a print is running;
    - the changer is not `ready`;
    - the head is mounted (the normal extrude applies);
    - an extruder is unknown;
    - the docked head is below its `min_extrude_temp`;
    - the length is above that extruder's `max_extrude_only_distance`.
  - If the script fails halfway anyway, the docked head's extruder stays active. The core sees that
    `toolhead.extruder` differs from the mounted head's extruder. It shows a changer note under the tabs with a
    button that activates the mounted head's extruder again.
  - Whether a head in its dock drips or soils the dock is the user's call; Sailhand does not ask.

Read in the sources before (2026-12-06), still valid:

- viesturz `klipper-toolchanger`: nothing blocks it; `SET_TOOL_TEMPERATURE` heats any tool; `ACTIVATE_EXTRUDER` is
  only called in `Tool.activate()`, which the next `SELECT_TOOL` runs if the extruder differs, so a manual switch is
  corrected there; an error in a macro sets the changer `uninitialized` (`_handle_command_error`).
- KTC v1 (`toollock.py`): `SET_TOOL_TEMPERATURE TOOL= CHNG_STATE=` heats any tool; parked tools fall to standby and
  off by timer (`idle_to_standby_time`, `idle_to_powerdown_time`) unless `CHNG_STATE=2`. KTC v2 and StealthChanger:
  not read.
- No plugin has a load macro per tool. Our Load runs `LOAD_FILAMENT` without parameters on the active extruder
  (`commands/resolve/filament.rs`); such macros often park and purge, which does not fit a head in its dock.

KTC v1 and v2 and StealthChanger are no source Sailhand detects, so they get nothing.

**Rejected:**

- The head list on both pages (a second home).
- A Tools tab for a tool changer alone: its map is fixed, the content is the heads.
- Keeping the picker only to choose the viewed head: a docked head's path has nothing to operate; its lanes are on
  the first tab anyway.
- A switch "Left · Right" for IDEX inside the head tab: one tab per mounted head says the same with the standard
  control.
- "Toolheads" as the word: familiar, but long and unlike the code; "Head" with `T<n>` as name is unambiguous.

**Deviations** (found while building D8, 2026-12-06; the code is the truth where it differs):

- The head tab is `FilamentTab.extruder`; with two mounted heads (IDEX) the second is chosen by
  `Navigation.filament-head-tab`, an index into `Printer.mounted-heads`. Changer › Heads has its own place
  (`Place.changer-heads`).
- The direct feed of a swappable head is a lane of its own for the commands: `LaneId::Head(name)`. Loading and
  unloading refuse while the head is docked (`CommandError::HeadNotMounted`, decided in the core; the tile carries
  `docked-head`), assigning a spool goes through the head's `T<n>` (`AssignToolSpool`), eject, material and
  temperature are refused (`NotForDirectFeed`). Its tile has no availability word and no gate commands.
- "Run T<n>" is `Command::RunTool`; it counts as a command that moves the machine, so it is locked in a print.
- A Happy Hare unit beside direct feeds gets its name from the core (`unit_name`), so its page can say "ERCF · on T0"
  next to "Direct"; a lone unit stays unnamed. The bypass sits on the page of the unit that has it, and on the last
  unit of gates where the units do not say.
- The per-head filter of `gate_pages` is gone with the per-head views: one range of pages for the whole machine.
- The Tools rows name the head a gate or lane feeds ("Gate 3 · on T0", `ToolMatchItem.head`, `AfcToolItem.head`)
  only where the machine has more than one head (`heads::lane_head`). The Heads list opens at the mounted head.
- The fake profile `toolchanger-mixed` (three heads, ERCF on the first) ties the unit to the head through
  `mmu_unit <name>.extruder_name`, as `toolchanger-mmu` does; whether Happy Hare allows fewer units than extruders is
  an assumption there. The snapshot scene `pages` is not meant for it (a tap in the gate dialog assumes a mounted head).

## Open questions

- **IDEX: which nozzle on which carriage.** Klipper's `[dual_carriage]` does not name an extruder; the link lives
  in the `T0`/`T1` macros. Options: the order convention (`extruder` on the first carriage), observing which
  carriage becomes primary when an extruder is activated, or a setting. Proposal: convention plus setting.
- **Happy Hare v4 together with a tool changer** (decided 2026-11-11): Happy Hare handles `Tn` and switches units,
  but never the head (no `ACTIVATE_EXTRUDER` in its code); that is up to the user's macros. The tree only joins: the
  gates of a unit hang at the head whose extruder the unit names. Which head is mounted comes from the tool changer.
- **AFC with a tool changer** (decided 2026-11-11): with viesturz's `toolchanger` object the heads come from it and
  the lanes from AFC. AFC's own tool changer (`[AFC_Toolchanger]`, written for the Snapmaker U1) is no viesturz
  object; there the `AFC_extruder`s with `toolchanger_unit` are the heads and `on_shuttle` tells the mounted one.
- **Several extruders into one nozzle**: `extruder_stepper.motion_queue` shows which extruder a stepper is synced to
  right now, so the link is known while it is synced. Whether an unsynced stepper still counts as a lane of that
  nozzle (from its `extruder:` option in the configuration) is open.
- Open from above: where IDEX modes live (Motion or Changer, D7/D8), combined temperature sensors, MCU per device,
  loading into a docked head, the detail view of a head.
