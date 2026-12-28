# Architecture

Goal: a lean, native touch UI for Klipper that runs directly on the printer host. The operator's workflows shape the UI;
what the printer has only decides whether a step is offered.

## Building blocks

```mermaid
flowchart LR
    subgraph ui [crates/ui – sailhand-ui]
        UI[ui/*.slint<br/>pages, components, globals]
    end
    subgraph app [crates/app – sailhand]
        P[presenter.rs<br/>state → globals]
        A[actions.rs<br/>callbacks → Command]
        S[settings_controller.rs]
        N[network_controller.rs]
        V[view.rs / format.rs<br/>pure derivations]
    end
    subgraph core [crates/core – sailhand-core]
        SVC[service/<br/>PrinterService, only collects]
        CMD[commands/<br/>Command → source]
        DOM[domain/*<br/>questions across sources]
        SRC[sources/*<br/>one module per origin]
        MR[moonraker/*<br/>JSON-RPC over WebSocket]
        SET[settings/, klipper_ini/, credentials.rs<br/>settings INI, credentials JSON]
        NET[network/*<br/>NetworkService]
    end
    M[(Moonraker / Klipper)]
    F[fake-moonraker]
    NM[(NetworkManager<br/>D-Bus, Linux)]

    UI -- callbacks --> A --> SVC
    SVC -- Snapshot / Event --> P --> UI
    P --> V
    P --> DOM
    S --> SET
    SVC --> CMD --> DOM --> SRC
    CMD --> SRC
    SVC --> SRC
    SVC --> MR --> M
    F -. replaces in tests .-> M
    N --> NET --> NM
```

| Crate                | Responsibility                                                                                    | Depends on                               |
| -------------------- | ------------------------------------------------------------------------------------------------- | ---------------------------------------- |
| `crates/core`        | Connection, the sources of the printer, questions across them, commands, settings. No UI code.    | tokio, tokio-tungstenite, reqwest, serde |
| `crates/ui`          | Slint UI (`ui/*.slint`) compiled to Rust. Kept free of the core, so core changes do not recompile it. | slint                                    |
| `crates/app`         | Binding of the UI to the core; binary `sailhand` (the only shipped program).                    | core, ui, slint                          |
| `crates/ui-snapshot` | Development tool: renders the UI headless to PNG against a running (fake) Moonraker, in scenes.   | app, core                                |
| `crates/icon-index`  | Checks `assets/icons` and generates `crates/ui/ui/icons.slint` and `assets/icons/overview.html`. | –                                        |
| `crates/android`     | Android entry point: a native activity that starts the same application.                          | app                                      |
| `fake-moonraker`     | Simulated Moonraker/Klipper for development and tests ([profiles](development.md#try-it-without-a-printer)). | axum, tokio                              |

## Core layers (`crates/core/src`)

Each layer only uses the ones before it, with one exception: `domain/` and `commands/` know each other. A setup step or
hint of the domain names the `Command` that carries it out, and `commands/resolve/` asks the domain what a command means
on this printer (heads, lanes, filament handling, main light). The program is one binary: the modules only structure the source code,
nothing is loaded at runtime or can be switched off. What is detected is used.

| Layer       | Folder                                  | What it does                                                                     |
| ----------- | --------------------------------------- | -------------------------------------------------------------------------------- |
| Transport   | `moonraker/`                            | JSON-RPC over WebSocket; knows no printer objects.                               |
| Sources     | `sources/<origin>`                      | One module per origin: detect, subscribe, read the state, know the commands.     |
| Domain      | `domain/`                               | Questions that need several sources; each answered in one place, with its order. |
| Service     | `service/`, `commands/`                 | Collects, publishes `Snapshot`s and `Event`s, resolves and sends commands.       |

Sources: `klipper/` (Klipper's own objects, one module per kind: `job`, `motion`, `extruder`, `heaters`, `devices`
(fans, LEDs), `filament_sensors`, `firmware_retraction`, `exclude_object`, `leveling`, `calibration` (bed mesh, bed screws, Z height, the modes Klipper waits in, pending `SAVE_CONFIG` items); `status.rs` puts them together,
`setup.rs` detects what is there; plus configuration, macros, tuning values), `moonraker_server/` (files, job
history, power, update manager, temperature and console stores, host information, WLED strips), `happy_hare/`,
`afc.rs`, `toolchanger.rs`, `tool_macros.rs` (the macros `T<n>` with `spool_id` and `active`), `spoolman.rs`,
`led_effect.rs`, `mainsail_config.rs` (layer pause macros), `macro_conventions.rs` (`LOAD_FILAMENT`,
`UNLOAD_FILAMENT`) and `gcode_file/` (the file of a print: bytes in, the extruded lines of one layer at a time out, as
Klipper reads the commands, with one module per slicer in `dialect/` and
`generic.rs` for all others, which knows the comments of every module; no network). `compat/` holds what older versions
of Happy Hare, AFC and Moonraker need: only there are versions compared or
variants of a field told apart, everything else knows the newest form. `Sources` (`sources/mod.rs`) holds what was detected, each optional source as `Option` or an empty
list, its variety as data (gates, sensors, LEDs). `PrinterStatus` is the state of all printer objects, Klipper's and
those of its plugins. Happy Hare counts only while it is enabled and at least version 4.1
(`PrinterStatus::happy_hare`); every rule that depends on it asks there. Each source also knows what it is told:
Klipper's methods and G-code in `klipper/commands.rs`, Happy Hare's in `happy_hare/commands.rs`, the others beside
their reader (`led_effect.rs`, `spoolman.rs`, `moonraker_server/power.rs`, `machine.rs`, `update_manager.rs`,
`wled.rs`), and what it asks (`files::list_call()`, `spoolman::fetch_state()`, ...); `service/queries.rs` only
sends those. `sources/fields.rs` reads single fields of the objects. `service/` has `session.rs` (handshake, login,
loop), `dispatch.rs` (commands) and `queries.rs`; `commands/` has `resolve/` with one module per area (heating,
lighting, filament, lanes, MMU, docked head, motion, layer pause, calibration) and `error.rs` (`CommandError`). Beside the layers `backlight/`
(brightness and standby: sysfs, ddcutil, simulated) and `network/` have their own services, and `app_update/` and
`release_notes.rs` ask GitHub for releases and their texts. `printers/` holds the saved printers, finds others on the
network (`discovery.rs`) and checks which answer. `report.rs` writes the diagnostic report (`--report`); `redact.rs`
takes out what identifies the printer or the network before a report or an exported log leaves the machine. The texts that name a command for people are in the app
(`command_name.rs`). G-code
of every source reaches Klipper through `klipper::commands::run_gcode`.

Domain, the main modules: `machine_tree.rs` (carriage, head, nozzle and lane as one tree, see
[multi-tool.md](multi-tool.md)), `heads.rs` and `changer.rs` (what the Filament and Changer pages show of it), `gate_pages.rs` (which lanes are tiles of the first Filament tab, and
their pages), `setup/`
(the setup helpers: steps, locks while printing, results; `pending.rs` alone maps what waits for `SAVE_CONFIG` to its step), `filament.rs` (what Load and Unload run, which filament sensors belong to the printer), `pause.rs` (what is
known about a pause, planning a pause at a layer), `spools.rs` (lanes, hints before a print), `estimates.rs` (print
time, weight, layers, flow; measured before estimated, see `sourced.rs`), `file_catalog.rs` (the file list joined
with metadata, last completed print and its spool), `filament_match.rs` (what the tools of a file ask for against the
filament of the gates or the spool: a verdict per tool, only a hint, never a lock), `prepared_job.rs` (the file prepared
as the job of the print page; kept only in the app and forgotten at a restart), `light.rs`, `screen_wake.rs`, `job_end.rs` (when the job Klipper shows ended, from the job
history, and the job Klipper lost in a shutdown or restart, which the print page shows as failed), `print_picture/`
(the own picture of a print, see below).

## Print picture

The print page's picture (`live_print_picture`) is made in the core, although pixels are otherwise the app's job: the
file is read and drawn in one worker thread of its own, so that neither the UI thread nor the async runtime waits for
it. The core knows no Slint and returns plain RGBA.

- `sources/gcode_file/` turns the file into lines per layer.
- `domain/print_picture/` has the view, the colours, the rasteriser, the bed under the print (`plate.rs`), the progress
  within a layer and `work.rs`, a state machine without network or clock that decides what to load and draw next.
- `service/print_picture/` connects it to the session: the file arrives in blocks of 1 MB (`Range` requests, shared
  download step in `service/downloads.rs`), the next one while the last is drawn, and the file itself is not stored; the
  finished pictures reach the UI through a `watch` channel. On Linux and Android the thread runs under `SCHED_IDLE`: it
  only gets the time nobody else wants, so Klipper on the same host goes first.
- `app/src/print_picture_view.rs` orders the place, the filament colours and the bed and picks the picture of the file on
  the page; `ui/pages/print-job.slint` shows it. The place (`PicturePlace`) is the size and the strips the page covers at
  the top and on the right (`PrintSpot`): the bed fills all of it, the part stands in the free room.

Without the setting there is no thread and no request.

**What is drawn next.** The app only says what is in sight (`PictureOrder`), `work.rs` decides, one file at a time: the
running print, then the prepared file, then the recent files on the idle print page (`PictureOrder::ahead`), the newest
first. Those go straight to the archive, and each tile changes from the slicer's picture to the own one when it is ready.
Out of sight that work rests and goes on later; a print or a prepared file ends it. An upload alone draws nothing. A
changed file is drawn once file list and metadata agree about it. Not on Android, where each file would come over Wi-Fi.

**Archive.** A finished drawing is kept, so that a file is read and drawn once per place of the picture.

- Per file up to two parts: `.drawing` (extent of the print, the view and the coverage per filament, still without
  colours, so that other filaments only recolour it) and `.portrait` (a finished picture in the colours of the file, for
  the file list and the recent files; widened with more of the bed, so that the part is in the middle, fills a wide tile
  and is whole in a square place). A print that was read to its end without a drawing of the whole part keeps the
  extent only. `domain/print_picture/kept.rs` packs and unpacks them, `service/print_picture/archive.rs` keeps the
  folder.
- The name of a part is a hash of format, path, size and modification time of the file: a changed file is another file,
  and `KEPT_FORMAT` goes up with every change of the drawing or the format. What cannot be read is deleted and drawn
  again.
- One folder per printer. An answered file list removes the parts of files that are gone; a failed request or an empty
  list (a share that is not mounted yet) removes nothing. A forgotten printer loses its folder. Above
  `print_picture_cache_mb` the longest unused parts go first (time of the last use = modification time, noted at most
  once a day to spare the SD card).
- Size per file at 800x480: 200 to 250 kB (measured with real files), so 50 MB hold about 200 files.

## Data flow

1. `PrinterService::start` runs a loop on the Tokio runtime: connect, `server.connection.identify`, `server.info`, and
   once `ready` `printer.objects.list` → `Sources::detect` → `printer.objects.subscribe` with the objects every source
   adds (`Sources::subscription`). The parameters of the macros are read once from `configfile.settings` at that point
   (`Sources::apply_settings`); the configuration only changes with a restart, which subscribes again.
2. `notify_status_update` is merged into the `ObjectStore`; `PrinterStatus::from_store` provides the typed view
   (heaters, motion, job, objects to exclude, and Happy Hare in `sources/happy_hare/`: gates, sensors, buffer,
   FlowGuard). Moonraker's WLED strips join the LEDs as `wled <strip>`: read when subscribing, every 5 s (Moonraker
   does not report changes) and from the answer of each command to a strip; `domain/light.rs` picks the main light
   among all of them. Some state lives in the service beside the store: heater targets (`PendingTargets`) and moves
   (`PendingMoves`) sent but not yet reported back, so quick taps build on each other; Happy Hare's pause timers
   converted once to this machine's clock (`PauseTimers`); and what each fan's tachometer has measured since Klipper
   started (`FanWatch`: the lowest speed with a settled reading; a fan that reports 0 rpm for 5 s at or above it counts
   as stalled, judged with each status update).
   Every new state goes to the UI as a `Snapshot` (status and sources) through a `watch` channel.
3. One-off data (files, metadata, thumbnails, power devices, updates, console, errors) arrives as `Event`. File
   details are fetched four at a time, and thumbnails arrive decoded (`files::ThumbnailImage`), so the UI thread only
   copies pixels. The temperature history comes from Moonraker's `server.temperature_store` when a chart opens
   (drawn by `app/src/chart.rs` and `history_view.rs`); which heaters and sensors have one is Klipper's
   `heaters.available_sensors`, the list Moonraker builds its store from. Spoolman is read through Moonraker's proxy: its state and the
   spools of the gates every minute and when Moonraker reports a change; the picker list on demand. The lanes
   (`MachineTree::lanes`: a gate each while Happy Hare has the say, otherwise the one active spool) are what the
   screens and the hints before a print are built from.
4. The UI calls `Actions` callbacks; `actions.rs` turns them into `Command`s. Intents such as `Level`, `ApplyPreset` or
   `LoadFilament` are resolved by `Command::resolve` into what this printer needs; `Command::to_call` hands the
   result to the source that carries it out, which builds the G-code or Moonraker call; moves are clamped to the
   axis range. `Command::print_effect` says for every command what it would do to a running print: the service refuses
   restarts, reboots and updates while a print runs, homing, leveling and probing likewise (the print resumes from
   that position), and moves of the axes, the extruder or the MMU while the print moves the machine, not while it is
   paused; the UI locks the same pages. Heater targets that were sent but not
   yet reported back are kept by the service and shown in the next `Snapshot`. Commands go onto the wire in the order they were
   sent (`Connection::start_call`); only the replies are awaited concurrently. A task per command would let two taps
   overtake each other, and a heater target is absolute.
5. `presenter.rs` runs in the Slint event loop (`slint::spawn_local`) and writes the globals `Printer` and `UiSettings`.
   The rows of the Slint models come from `items.rs`; lists are updated with `items::replace_rows`, which changes
   rows in place, so a tap on a button in a row survives the next status update.
   One area each is written by its own module next to it: `mmu_view.rs` (Happy Hare, tools and what the job's file
   asks of them), `files_view.rs` (file list, marks and the prepared file), `spool_view.rs` (Spoolman), `macro_view.rs` (macros and their
   form), `console_view.rs` (console), `status_view.rs` (status bar and flyout, the layout of the list is
   `status_log::layout`), besides `calibration_view.rs`, `setup_view.rs` (Actions › Setup: helpers, steps, last results), `history_view.rs` and `objects_view.rs`. The presenter keeps the
   cache, routes events and writes the rest of the snapshot in small `show_*` steps.
   What does not come from the printer in use has a controller of its own that writes its global and takes its
   callbacks: `settings_controller.rs` (settings file), `printers_controller.rs` (saved and found printers),
   `network_controller.rs`, `backlight_controller.rs` (brightness, standby) and `update_controller.rs` (Sailhand's own
   update check). `update_dialog.rs` fills the dialog of an entry in Updates.
6. Connection loss: state `disconnected`, retry after 2 s, the pause doubling up to 15 s (`service/retry.rs`) and
   starting again at 2 s after a connection or with another printer; Klippy shutdown/restart via `notify_klippy_*` and
   `server.info` polling.
7. Authorization (`moonraker/access.rs`, `credentials.rs`): everything runs over the WebSocket, Moonraker offers its
   `/access/*` endpoints as JSON-RPC methods too. `identify` carries the stored API key, or an access token from
   `access.refresh_jwt` with the stored refresh token. Refused (Moonraker's 401 arrives as RPC code -32602) means
   state `login-required`: the session stays open, commands fail, and `PrinterService::log_in` calls `access.login`
   on the same connection, which authorizes it; only the refresh token is stored. A key that Moonraker refuses where it
   trusts the machine anyway is dropped for that connection; if Moonraker then refuses the connection itself
   (`sources/compat/moonraker.rs`), a new one is opened without the key. While a login is asked for, one HTTP request fetches
   Moonraker's reason, which the WebSocket does not tell. A 403 while connecting (`allowed_hosts`) is the state
   `address-refused`, tried again like a lost connection. An authorized connection asks `server.info` every 30 s,
   because Moonraker sends nothing to a connection whose user logged out elsewhere, not even the logout. Thumbnails
   over HTTP get a one-time token (`access.oneshot_token`, `?token=`), valid only for the same `Host` header, so `Endpoint` writes the host for
   both alike. The credentials stay in
   `~/.config/sailhand/credentials.json` (mode 0600) also when the settings lie in `printer_data/config`, which
   Moonraker serves and which is often backed up to git.
8. Network: `NetworkService` (own task, `NetworkCommand` in, `NetworkState`/`NetworkNotice` out) uses the backend
   `networkmanager.rs` (zbus, only compiled on Linux) or `simulated.rs` (feature `dev-mode`: `--simulate-network`, tests). The
   `NetworkController` only offers management when the backend is available **and** Moonraker is local
   (`Endpoint::is_local`); otherwise it shows the host interfaces from `machine.system_info` read-only.

## UI (`crates/ui/ui`)

- `app.slint`: window 800x480 (grows with the screen), navigation rail over the full height, status bar and page
  beside it, overlays.
- `state.slint`: globals `Printer` (read-only), `UiSettings`, `Navigation`, `Confirm` and the other state globals; it re-exports
  `structs.slint` (enums and row structs) and `actions.slint` (`Actions`, callbacks). `state-icons.slint`: `StateIcons`.
- `components/`: `controls.slint` (IconButton, ToggleRow, StepSelector, TabBar, Card, ValueTile, ProgressBar,
  ScrollList, TouchSlider, SliderRow, Note, TextWithValue, IconLabel), `filament-swatch.slint` (FilamentSwatch and FilamentText, how every filament looks), `dialog.slint` (the look all dialogs
  share), `confirm-dialog.slint`, `messages-flyout.slint`, `keyboard.slint` (on-screen keyboard and keypad),
  `entry-dialogs.slint` (text and number entry), `macro-form.slint`, `print-dialogs.slint` (exclude objects, layer
  pause), `calibration-dialog.slint`, `spool-dialog.slint`, `mmu-tiles.slint`, `thumbnail.slint`, `chrome.slint` (navigation; status bar from
  `StatusText` with what is running and the newest message, `StatusValues` and `StopButton`), `page-frame.slint`
  (where navigation, status bar and content lie), `layout.slint` (the containers of a page), `system-tabs.slint`, `commands-tabs.slint`, `history.slint` (temperature chart), `light.slint` (light panel),
  `bed-map.slint` (objects on the bed), `bed-mesh.slint` (mesh map and profiles), `filament-path.slint`,
  `spool-strip.slint`, `busy-wheel.slint`. Messages (errors and informations) are kept in `status_log.rs`, pure logic
  that `status_view.rs` shows. Colours of filament are one struct, `BarColors` (up to six colours and whether they
  run along the filament), which `FilamentSwatch` draws.
- `pages/`: print (the job or prepared file in `print-job.slint`, the newest files in `recent-files.slint`, the file list in `files.slint`), motion (tabs Axes and Pads, Tune and Expert from `tune.slint`), the Actions tabs (`commands-tabs.slint`): routines (Macros in `macros.slint` and Setup in `setup.slint`, the step contents in `setup-steps.slint`) and console, temperature, filament (the
  tab Gates, Lanes or Spools in `mmu.slint` with the dialogs in `mmu-dialogs.slint`, and a tab per mounted head;
  otherwise the extruder alone), changer (Heads in `changer-heads.slint`, Tools in `mmu-tools.slint` or
  `afc-tools.slint`, Service in `mmu-service.slint` or `afc-service.slint`, Sensors), and the system tabs: system
  (machine), updates, printers, settings (sections Display, Colours, Network in `network.slint`, Status bar, Access,
  Logs, Macros, About); connection replaces the printer pages while
  Moonraker or Klipper is not ready or wants a login.
- Only `PageFrame` and the containers in `layout.slint` know how things are arranged. A page puts its areas into a
  `SplitPane` (`MainArea`, `SideArea` with a fixed size, `ActionBar` for the page's actions) and places them with
  `Arrange`; columns inside a card, a row or a dialog are its own. `Arrange` holds the form in one place. The
  containers are grids, as Slint's `FlexboxLayout` does not share out free room; the indices run without gaps, since
  an empty grid row still costs its spacing.
- `preview/`: small components with sample data (`sample.slint`) for `scripts/ui-preview.sh`, never imported by the app.
- Pages only read globals and only call `Actions`/`Confirm`; printer-related logic belongs in the core.
- Touch rules: controls at least 56 px (`Theme.touch`), confirmation for cancel, emergency stop and host actions;
  Filament and the Axes tab of Motion are locked while printing, and in Setup the steps that move the machine or interrupt
  the print (`domain/setup`); the window leaves Filament when a print starts and Motion shows its Tune tab instead
  (`app.slint`, `motion.slint`).
- No scrolling except for lists of any length (files, macros, console, networks): `ScrollList` with a slim bar that
  can be dragged or tapped. Coarse values such as the fan speed use `TouchSlider`. One list per kind of item.
- Texts in English with `@tr(...)`, so translations can be added later without code changes.
- Icons: `assets/icons/<category>/<category>-<name>.svg`, single colour (`currentColor`), tinted with `colorize`.

## Display on the device

- Default is the winit backend: a window on the desktop, fullscreen under `cage` on the printer (kiosk compositor,
  `scripts/install.sh`). `cage -d` hands the frame to the server, which draws none; without it winit keeps room for
  its own title bar after leaving fullscreen (black bar at the bottom). Renderer: FemtoVG (OpenGL ES 2.0) with the software renderer as fallback
  (`SLINT_BACKEND=winit-software`).
- The layout is made for 800x480. `display.rs` scales the window so that this size just fits into the real one
  (`min(width / 800, height / 480)`); the window is then as large as the design size on one axis and larger on the
  other. The scale of the system is not used, and `SLINT_SCALE_FACTOR` switches the fitting off. The fitting lives in
  the one winit event filter (`app::watch_window_events`): Slint keeps only one per window. There is one
  form, landscape, for every display size; portrait is planned as a second form with a design size of its own, scaled
  in the same way, not as a layout that adapts step by step.
- No mouse pointer in the kiosk (`--fullscreen`, as both services start it): `kiosk_pointer.rs` writes a cursor theme
  of transparent pointers to `$XDG_RUNTIME_DIR/sailhand-cursors` and sets `XCURSOR_PATH`/`XCURSOR_THEME` before the
  window exists. Hiding the pointer through the window does not last, because Slint shows it again with every change
  of the pointer shape, and a tap is a pointer event to Slint. cage hides its pointer by itself only when no pointing
  device is attached; the BTT HDMI5 also registers as a mouse. On the desktop, in a window and in fullscreen switched
  on in the settings, the system's pointer stays.
- Fallback for displays without DRM/KMS (only a framebuffer driver such as fbtft, no `/dev/dri/card*`):
  `--framebuffer` sets a small Slint platform of its own (`framebuffer/`): the software renderer draws into a picture
  in memory, a thread copies only the changed rectangle to `/dev/fbN`, and input comes through libinput. Slint's
  `linuxkms` backend copies the whole picture on every change; fbtft sends every changed line over SPI (about 0.3 s
  for a 480x320 picture at 12.5 MHz), and the event loop read touches late. There are no winit events: the layout is
  fitted once when shown, and the input handling feeds the standby. The verbose log names only writes to the display of
  50 ms and more. The installer starts it without cage and only
  when no DRM device exists; cage with the GPU stays the standard.
- Builds for `aarch64`, `armv7` and `x86_64` run in CI in an Ubuntu 22.04 container: glibc 2.35, the oldest maintained
  system with `cage` and `seatd`, so one build runs on Ubuntu 22.04/24.04 and Debian Bookworm/Trixie.

## Extending

- **New command**: variant in `Command`, its G-code or call in the module of its source (with a test) and one line
  in `to_call` that hands it there (or, if what the printer has decides what it means, an intent resolved in
  `Command::resolve`); its effect on a running print in `Command::print_effect` (the compiler asks for it); callback in
  `actions.slint` (`Actions`), wiring in `actions.rs`, control on the page. A command that asks first also needs a
  value in `ConfirmAction` and its branch in `Confirm.execute` (`state.slint`); the compiler does not notice a missing
  branch.
- **New source** (a plugin, a Moonraker component, a macro convention): its own module in `sources/` with detection
  (a field in `Sources`, `Option` or a list), its objects in `Sources::subscription`, its reader and tests; property
  in `Printer` and assignment in `presenter.rs`. An existing source grows inside its module. A source of tools,
  heads, nozzles or lanes (tool changer, filament changer, IDEX) follows the draft in [multi-tool.md](multi-tool.md).
- **New question across sources** or **derived value** (e.g. a measurement and a slicer estimate): one function in
  `domain/`, which decides the order of the sources, returns a `Sourced` value where it names its source, and gets a
  test per source. `view.rs` only formats it (a prediction gets a `~`).
- **New page**: `pages/<name>.slint`, entry in `Page`, `NavRail` and `app.slint`; check with `ui-snapshot`.
- **Extend the fake**: method in `fake-moonraker/src/session.rs`, G-code in `fake-moonraker/src/gcode/` (one module per
  area: motion, heating, macros, calibration, Happy Hare; `gcode.rs` dispatches), printer state in `printer/`, plus a test.

## Checks

- `scripts/verify.sh [--snapshot[=<scenes>]]` runs the checks below in one go (fmt, clippy, tests, build, previews, and
  the snapshot scenes on request) and prints OK or FAIL per step. A skill check runs too, but only where `.claude/` exists:
  it is a local folder, not part of the repository.
- `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace` (includes end-to-end tests of the
  service against the fake and the icon set check).
- `scripts/ui-preview.sh [-n temperature]` renders the previews in `crates/ui/ui/preview`
  with `slint-viewer` in under a second each, without building Rust code. A preview is a small component that
  inherits `AppWindow` and fills the globals with sample data (`preview/sample.slint`); the same files open in the
  Slint live preview of VS Code. The app never imports this folder. Fastest way to check layouts; keep the sample
  data in line when globals change (the script fails on compile errors).
- `scripts/ui-snapshot.sh`, or `cargo run -p ui-snapshot`
  against a running fake, renders the pages
  as PNG without a window (the scenes live in `crates/ui-snapshot/src/scenes/`). Scenes: `pages`, `spools`, `toolchanger`, `lanes`, `network`,
  `taps`, `typing`, `macros`, `calibrate`, `setup`, `setup-steps`, `z-height`, `printing`, `shutdown`, `print-picture`;
  without a choice they run in five groups side by side, each against its own fake. `idle` is slow and runs only when
  chosen (or with `all`), `login` only when chosen by name (the fake then wants a login).

## Development mode

Cargo feature `dev-mode` (default of `crates/app`, passed on to `crates/core`) bundles everything that is only meant
for development: today the simulated networks and backlight and the options `--simulate-network` and `--simulate-backlight`. Release builds use
`--no-default-features`; CI runs Clippy for that configuration too. `cargo test --workspace` includes `dev-mode`
because `crates/ui-snapshot` requires it.
