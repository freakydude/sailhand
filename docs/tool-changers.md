# Tool changers

Sailhand works with [klipper-toolchanger](https://github.com/viesturz/klipper-toolchanger),
[klipper-toolchanger-easy](https://github.com/jwellman80/klipper-toolchanger-easy) and the tool changer of
[AFC](afc.md), also with a multi-material unit on a head.

![Heads of a tool changer](screenshots/toolchanger-heads.png)

## What you can do

- See every head with its spool, nozzle temperature and state.
- Select, pick up and drop a head on Changer → Heads.
- Choose a spool for a head, even while it is parked.
- After a problem: **Initialize**, **Recover** or **Activate** appear where they help.
- With a multi-material unit on a head: see its gates, one page per unit.

| ![Filament page](screenshots/toolchanger-filament.png) | ![Gates of a head](screenshots/toolchanger-mmu.png) | ![Service](screenshots/changer-toolchanger-service.png) |
| ------------------------------------------------------ | --------------------------------------------------- | ------------------------------------------------------- |
| A tile per head                                        | An ERCF on T0                                       | State, Initialize and Recover                           |

Loading a head that is parked:

| Setup                              | What happens                                                              |
| ---------------------------------- | ------------------------------------------------------------------------- |
| klipper-toolchanger, -easy         | You can heat, extrude and retract in the dock. **Load** needs the head picked up. |
| AFC's tool changer                 | AFC picks the head up by itself and loads it.                             |
| Happy Hare on a head               | Loading waits until the head is picked up.                                |

## Spools of tool heads

Moonraker knows one active spool, but each head has its own. As in Fluidd and Mainsail, the macro of each head remembers
its spool. AFC does this by itself; with klipper-toolchanger and -easy set it up once.

**1. Remember the spool.** Give the macro of every head these two variables:

```ini
[gcode_macro T0]
variable_spool_id: None
variable_active: False
gcode:
  # your tool change, e.g. a call of the plugin's command
```

The plugins register `T<n>` themselves but skip names that already have a macro. So your `T<n>` has to call the plugin's
tool change.

**2. Tell Moonraker.** Add the two macros of the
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

**3. Call it at every head change**, in `T<n>` after the head has changed:

```text
SET_ACTIVE_SPOOL ID={printer["gcode_macro T0"].spool_id}
```

<details>
<summary>What Sailhand sends, and limits</summary>

Choosing a spool for a head sends what Fluidd and Mainsail send; the second line only with `[save_variables]`:

```text
SET_GCODE_VARIABLE MACRO=T0 VARIABLE=spool_id VALUE=12
SAVE_VARIABLE VARIABLE=t0__spool_id VALUE=12
```

- The saved name is lower case, as in Fluidd v1.32.0+ and Mainsail v2.14.0+. Restoring it at start-up is up to your
  macros.
- When `active` is true, choosing a spool also sets Moonraker's active spool.
- `color` of a `T<n>` macro is not read.
- Happy Hare's `update_t_macros` writes `spool_id` and `color` to the `T<n>` macros up to the number of gates. If heads
  and Happy Hare tools share these names, the spool of a head can be overwritten.

</details>
