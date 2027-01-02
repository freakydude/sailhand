//! Transfers core state and events into the Slint globals. Runs on the UI thread only.

use crate::bed_mesh_view::mesh_name_problem_text;
use crate::calibration_view::CalibrationView;
use crate::command_name::{command_name, running_label};
use crate::console_view::ConsoleView;
use crate::files_view::{FilePicture, FileState, FilesView};
use crate::history_view::HistoryView;
use crate::items::{
    active_spool_note, compared_tool_items, connection_name, fan_item, fans_part_fan_first, filament_sensor_item,
    float_model, head_item, head_nozzles, heater_item, heaters_by_head, host_interface_item, keeping_parts,
    led_effect_item, led_item, no_head_selected, power_item, replace_rows, selected_head, sensor_item, split_tuning,
    spool_in_use_target, spool_tool, tuning_item, update_item,
};
use crate::macro_view::MacroView;
use crate::mmu_view::{JobFile, MmuView, SpoolContext};
use crate::objects_view::ObjectsView;
use crate::print_lanes::{self, FilamentSources};
use crate::print_picture_view::{self, PageSpot, PrintPictureView};
use crate::prompt_view::PromptView;
use crate::sensors_view::PathSensorsView;
use crate::setup_view::SetupView;
use crate::spool_view::{SpoolView, SpoolmanLine};
use crate::status_view::StatusView;
use crate::{
    AppWindow, AxisEntryItem, Backlight, FanItem, FilamentSensorItem, HeadItem, HeaterItem, HostInterfaceItem,
    LedEffectItem, LedItem, Navigation, Network, Page, PowerItem, Printer, RoutinesTab, SensorItem, ToolMatchItem,
    TuningItem, UiSettings, UpdateItem,
};
use crate::{axes_view, bed_map, format, thumbnail, view};
use chrono::Local;
use sailhand_core::clock;
use sailhand_core::domain::active_spool::active_spool_mismatch;
use sailhand_core::domain::covered_prompts::hub_reset;
use sailhand_core::domain::faults;
use sailhand_core::domain::filament::{self, FilamentHandling};
use sailhand_core::domain::filament_match::{self, ToolMatch};
use sailhand_core::domain::heads::{self, ChangerNote, HeadRow};
use sailhand_core::domain::job_end::{self, ClearedJob, Clearing, ShownJob};
use sailhand_core::domain::machine_tree::LaneId;
use sailhand_core::domain::macro_runs::{MacroRun, macro_name};
use sailhand_core::domain::prepared_job::PreparedJob;
use sailhand_core::domain::print_events::is_print_event;
use sailhand_core::domain::print_hints;
use sailhand_core::domain::print_picture::{PictureImage, PictureOrder, PicturePlace, PrintPicture, tool_colours};
use sailhand_core::domain::routines::{Routine, routine_of};
use sailhand_core::domain::setup;
use sailhand_core::domain::setup::{ResultWatcher, SetupResults, run_result};
use sailhand_core::domain::spools::{self, Lane};
use sailhand_core::domain::temperature_limits::{BarReading, HeaterWatch};
use sailhand_core::domain::{chamber, estimates, light, pause};
use sailhand_core::sources::PrinterStatus;
use sailhand_core::sources::afc;
use sailhand_core::sources::klipper::commands::{MeshNameProblem, mesh_name_problem};
use sailhand_core::sources::klipper::{Axis, BED_HEATER, KlippyState, Leveling, moves, tuning};
use sailhand_core::sources::klipper::{ExtruderState, Heater, PrintJob, PrintState};
use sailhand_core::sources::moonraker_server::files::{FileEntry, FileMetadata, ThumbnailImage};
use sailhand_core::sources::moonraker_server::gcode_store::{ConsoleKind, ConsoleLine};
use sailhand_core::sources::moonraker_server::history::{FinishedJob, PrintHistory};
use sailhand_core::sources::moonraker_server::prompt::CLOSE_GCODE as CLOSE_PROMPT_GCODE;
use sailhand_core::sources::moonraker_server::update_manager::UpdateInfo;
use sailhand_core::sources::spoolman::{Spool, SpoolmanState};
use sailhand_core::sources::toolchanger::ToolchangerStatus;
use sailhand_core::step_choices::{DEFAULT_EXTRUDE_MM, nearest_step};
use sailhand_core::{Access, Command, ConnectionState, Event, PrinterService, Query, Snapshot};
use slint::{ComponentHandle, Image, Model, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

type SnapshotObserver = Box<dyn Fn(&Snapshot)>;
type ResultsObserver = Box<dyn Fn(&str, &SetupResults)>;
type SpeedObserver = Box<dyn Fn(f64)>;

/// The light and the chamber chosen in the settings of the printer in use; `None` while there is no entry (found by
/// name then), an empty name for none. See [`sailhand_core::settings::SavedPrinter::light`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DisplayChoices {
    pub light: Option<String>,
    pub chamber: Option<String>,
}
type ConsoleObserver = Box<dyn Fn(&ConsoleLine)>;
type UpdatesObserver = Box<dyn Fn()>;

#[derive(Default)]
struct Cache {
    snapshot: Snapshot,
    files: FileState,
    spoolman: SpoolmanState,
    /// Spoolman has answered at least once; before that it is not known to be offline.
    spoolman_known: bool,
    /// The spools of the picker, most recently used first.
    spool_list: Vec<Spool>,
    /// The entries of Moonraker's update manager, for the dialog of an entry.
    updates: Vec<UpdateInfo>,
    /// The newest job of the history, for the end of a finished print.
    newest_job: Option<FinishedJob>,
    /// The lost job cleared from the print page, which the history would bring back.
    cleared_job: Option<ClearedJob>,
    /// The spool of a printer with one lane, for the weight of the filament a job uses.
    single_lane_spool: Option<Spool>,
    /// The file of the job the print page shows, to notice when it changes.
    shown_filename: String,
    /// The file prepared as the job of the print page.
    prepared: PreparedJob,
}

pub struct Presenter {
    window: slint::Weak<AppWindow>,
    service: PrinterService,
    cache: RefCell<Cache>,
    /// Last logged source of each derived value, so that a change is logged once.
    origins: RefCell<HashMap<&'static str, &'static str>>,
    /// Which heaters have reached their target, for the colour of their temperature.
    heater_watch: RefCell<HeaterWatch>,
    heaters: Rc<VecModel<HeaterItem>>,
    heads: Rc<VecModel<HeadItem>>,
    mounted_heads: Rc<VecModel<i32>>,
    sensors: Rc<VecModel<SensorItem>>,
    fans: Rc<VecModel<FanItem>>,
    leds: Rc<VecModel<LedItem>>,
    led_effects: Rc<VecModel<LedEffectItem>>,
    tuning: Rc<VecModel<TuningItem>>,
    history: HistoryView,
    /// The lengths the Filament page offers, set again only when the configuration changes them.
    /// The lengths for extruding as configured, and the lengths and limit last shown.
    extrude_choices: RefCell<Vec<f64>>,
    extrude_lengths: RefCell<(Vec<f64>, f64)>,
    filament_sensors: Rc<VecModel<FilamentSensorItem>>,
    axis_entries: Rc<VecModel<AxisEntryItem>>,
    prepared_hints: Rc<VecModel<SharedString>>,
    path_sensors: PathSensorsView,
    print_objects: ObjectsView,
    calibration: CalibrationView,
    setup: SetupView,
    /// The last setup results of the printer in use (by its address), as the settings keep them.
    setup_results: RefCell<(String, SetupResults)>,
    result_watcher: RefCell<ResultWatcher>,
    results_observer: RefCell<Option<ResultsObserver>>,
    /// Keeps the speed chosen to measure a rotation distance with.
    speed_observer: RefCell<Option<SpeedObserver>>,
    mmu: MmuView,
    files: FilesView,
    spools: SpoolView,
    macros: MacroView,
    console: ConsoleView,
    prompt: PromptView,
    snapshot_observer: RefCell<Option<SnapshotObserver>>,
    ready_observer: RefCell<Option<SnapshotObserver>>,
    display_choices: RefCell<DisplayChoices>,
    console_observer: RefCell<Option<ConsoleObserver>>,
    updates_observer: RefCell<Option<UpdatesObserver>>,
    power_devices: Rc<VecModel<PowerItem>>,
    updates: Rc<VecModel<UpdateItem>>,
    host_interfaces: Rc<VecModel<HostInterfaceItem>>,
    /// Commands from here that wait long for their answer, oldest first (`Event::CommandRunning`).
    running_commands: RefCell<Vec<(u64, Command, String)>>,
    /// The printer and its print state the UI followed last; `None` while it is not ready.
    followed_print: RefCell<Option<(String, PrintState)>>,
    /// Outside the cache: setting and picture place outlive a change of the printer.
    print_picture: RefCell<PrintPictureView<Image>>,
    status: Rc<StatusView>,
}

impl Presenter {
    pub fn new(window: &AppWindow, service: PrinterService) -> Rc<Self> {
        let presenter = Rc::new(Self {
            window: window.as_weak(),
            service,
            cache: RefCell::default(),
            origins: RefCell::default(),
            heater_watch: RefCell::default(),
            heaters: Rc::default(),
            heads: Rc::default(),
            mounted_heads: Rc::default(),
            sensors: Rc::default(),
            fans: Rc::default(),
            leds: Rc::default(),
            led_effects: Rc::default(),
            tuning: Rc::default(),
            history: HistoryView::new(window),
            extrude_choices: RefCell::new(DEFAULT_EXTRUDE_MM.to_vec()),
            extrude_lengths: RefCell::default(),
            filament_sensors: Rc::default(),
            axis_entries: Rc::default(),
            prepared_hints: Rc::default(),
            path_sensors: PathSensorsView::default(),
            print_objects: ObjectsView::default(),
            calibration: CalibrationView::default(),
            setup: SetupView::default(),
            setup_results: RefCell::default(),
            result_watcher: RefCell::default(),
            results_observer: RefCell::default(),
            speed_observer: RefCell::default(),
            mmu: MmuView::default(),
            files: FilesView::default(),
            spools: SpoolView::default(),
            macros: MacroView::default(),
            console: ConsoleView::default(),
            prompt: PromptView::new(window),
            snapshot_observer: RefCell::default(),
            ready_observer: RefCell::default(),
            display_choices: RefCell::default(),
            console_observer: RefCell::default(),
            updates_observer: RefCell::default(),
            power_devices: Rc::default(),
            updates: Rc::default(),
            host_interfaces: Rc::default(),
            running_commands: RefCell::default(),
            followed_print: RefCell::default(),
            print_picture: RefCell::default(),
            status: StatusView::new(window),
        });
        let printer = window.global::<Printer>();
        printer.set_heaters(ModelRc::from(presenter.heaters.clone()));
        printer.set_heads(ModelRc::from(presenter.heads.clone()));
        printer.set_mounted_heads(ModelRc::from(presenter.mounted_heads.clone()));
        printer.set_sensors(ModelRc::from(presenter.sensors.clone()));
        printer.set_fans(ModelRc::from(presenter.fans.clone()));
        printer.set_leds(ModelRc::from(presenter.leds.clone()));
        printer.set_led_effects(ModelRc::from(presenter.led_effects.clone()));
        printer.set_tuning(ModelRc::from(presenter.tuning.clone()));
        printer.set_filament_sensors(ModelRc::from(presenter.filament_sensors.clone()));
        printer.set_axis_entries(ModelRc::from(presenter.axis_entries.clone()));
        printer.set_prepared_hints(ModelRc::from(presenter.prepared_hints.clone()));
        presenter.path_sensors.bind(&printer);
        presenter.print_objects.bind(&printer);
        presenter.calibration.bind(&printer);
        presenter.setup.bind(&printer);
        presenter.mmu.bind(&printer);
        presenter.files.bind(&printer);
        presenter.spools.bind(&printer);
        presenter.macros.bind(&printer);
        presenter.console.bind(&printer);
        printer.set_power_devices(ModelRc::from(presenter.power_devices.clone()));
        printer.set_updates(ModelRc::from(presenter.updates.clone()));
        window.global::<Network>().set_host_interfaces(ModelRc::from(presenter.host_interfaces.clone()));
        presenter
    }

    /// Connects the service's channels to the UI (asynchronously in the Slint event loop).
    pub fn follow(self: &Rc<Self>, channels: sailhand_core::ServiceChannels) -> Result<(), slint::EventLoopError> {
        let sailhand_core::ServiceChannels { mut snapshots, mut events, mut pictures } = channels;
        let presenter = Rc::clone(self);
        slint::spawn_local(async move {
            loop {
                let snapshot = snapshots.borrow_and_update().clone();
                presenter.apply_snapshot(&snapshot);
                if snapshots.changed().await.is_err() {
                    break;
                }
            }
        })?;
        let presenter = Rc::clone(self);
        slint::spawn_local(async move {
            while let Some(event) = events.recv().await {
                presenter.handle_event(event);
            }
        })?;
        let presenter = Rc::clone(self);
        slint::spawn_local(async move {
            while pictures.changed().await.is_ok() {
                let picture = pictures.borrow_and_update().clone();
                presenter.apply_print_picture(picture.as_ref());
            }
        })?;
        Ok(())
    }

    /// The newest picture of the print, see [`sailhand_core::ServiceChannels::pictures`].
    pub fn apply_print_picture(&self, picture: Option<&PrintPicture>) {
        let picture = picture.and_then(|picture| {
            let PictureImage { width, height, pixels } = &picture.image;
            Some((picture.filename.clone(), thumbnail::rgba_image(*width, *height, pixels)?))
        });
        self.print_picture.borrow_mut().store(picture);
        if print_picture_view::shows_at_once(self.snapshot().status.job.state) {
            self.show_print_picture();
        }
    }

    /// Where the print page would show a picture.
    pub fn set_picture_spot(&self, spot: PageSpot) {
        self.print_picture.borrow_mut().set_spot(spot);
        self.reorder_print_picture();
    }

    pub fn set_live_print_picture(&self, wanted: bool) {
        self.print_picture.borrow_mut().set_wanted(wanted);
        self.service.show_own_pictures(wanted);
        self.renew_thumbnails();
        self.show_print_picture();
        self.reorder_print_picture();
    }

    /// Asks again for the picture of every file, own or the slicer's.
    fn renew_thumbnails(&self) {
        let filenames = {
            let mut guard = self.cache.borrow_mut();
            let cache = &mut *guard;
            cache.files.thumbnails.clear();
            cache.files.catalog.with_details()
        };
        self.show_file_rows();
        self.show_job_thumbnail();
        for filename in filenames {
            self.service.query(Query::FileDetails { filename });
        }
    }

    fn reorder_print_picture(&self) {
        let snapshot = self.snapshot();
        let lanes = self.lanes(&snapshot);
        self.order_print_picture(&snapshot, &lanes);
    }

    /// Tells the core which picture the print page wants. While the printer is not ready the last order stands, as its
    /// filaments are not to be trusted then; the core would take them for a change of filament.
    fn order_print_picture(&self, snapshot: &Snapshot, lanes: &[Lane]) {
        let Some(window) = self.window.upgrade() else { return };
        let place = self.print_picture.borrow().place(window.window().scale_factor());
        if place.is_some() && !is_ready(snapshot) {
            return;
        }
        let order = place.map(|place| self.picture_order(place, snapshot, lanes));
        if let Some(news) = self.print_picture.borrow_mut().news_for_core(order) {
            self.service.set_print_picture(news);
        }
    }

    /// Unless a job stands in their place; that the core knows itself.
    fn are_recent_files_in_sight(&self) -> bool {
        let Some(window) = self.window.upgrade() else { return false };
        let navigation = window.global::<Navigation>();
        navigation.get_page() == Page::Print && !navigation.get_files_open()
    }

    fn picture_order(&self, place: PicturePlace, snapshot: &Snapshot, lanes: &[Lane]) -> PictureOrder {
        let status = &snapshot.status;
        let cache = self.cache.borrow();
        let metadata = cache.prepared.job_file(&status.job).and_then(|file| cache.files.catalog.metadata(file));
        PictureOrder {
            place,
            prepared: cache.prepared.path().map(str::to_owned),
            tool_colours: tool_colours(metadata, status, lanes, &snapshot.sources.klipper),
            bed: status.motion.bed(),
            ahead: cache.files.wanted_pictures(),
            is_ahead_resting: !self.are_recent_files_in_sight(),
        }
    }

    /// The own picture if it is of the file on the page: the prepared one, else the shown job's.
    fn show_print_picture(&self) {
        let Some(window) = self.window.upgrade() else { return };
        let printer = window.global::<Printer>();
        let cache = self.cache.borrow();
        let view = self.print_picture.borrow();
        let picture = view.picture_of(cache.prepared.path().unwrap_or(&cache.shown_filename));
        printer.set_has_print_picture(picture.is_some());
        printer.set_print_picture(picture.cloned().unwrap_or_default());
    }

    pub fn snapshot(&self) -> Snapshot {
        self.cache.borrow().snapshot.clone()
    }

    /// The index of the print object under a tap on the bed map, see [`bed_map::object_at_tap`].
    pub fn print_object_at(&self, x_share: f64, y_share: f64, reach_share: f64) -> Option<usize> {
        let cache = self.cache.borrow();
        let status = &cache.snapshot.status;
        let bed = status.motion.bed()?;
        bed_map::object_at_tap(&status.print_objects, bed, x_share, y_share, reach_share)
    }

    /// The lengths from the settings file; shown with the next snapshot.
    pub fn set_extrude_choices(&self, lengths: Vec<f64>) {
        *self.extrude_choices.borrow_mut() = lengths;
        *self.extrude_lengths.borrow_mut() = Default::default();
    }

    /// Offers all configured lengths, those above Klipper's limit disabled; a selected length that is disabled falls
    /// back to the nearest one that is not.
    fn set_extrude_lengths(&self, window: &AppWindow, extruder: &ExtruderState) {
        let lengths = extruder.extrude_lengths(&self.extrude_choices.borrow());
        let limit = extruder.extrude_limit();
        if *self.extrude_lengths.borrow() == (lengths.clone(), limit) {
            return;
        }
        let printer = window.global::<Printer>();
        printer.set_extrude_lengths(float_model(&lengths));
        printer.set_extrude_limit(limit as f32);
        let enabled: Vec<f64> = lengths.iter().copied().filter(|length| *length <= limit).collect();
        let settings = window.global::<UiSettings>();
        let selected = f64::from(settings.get_extrude_length());
        if !enabled.contains(&selected) {
            settings.set_extrude_length(nearest_step(&enabled, selected) as f32);
        }
        *self.extrude_lengths.borrow_mut() = (lengths, limit);
    }

    /// Brings the whole UI up to date with a snapshot of the printer.
    pub fn apply_snapshot(&self, snapshot: &Snapshot) {
        let Some(window) = self.window.upgrade() else { return };
        if let Some(observer) = self.snapshot_observer.borrow().as_ref() {
            observer(snapshot);
        }
        let printer = window.global::<Printer>();
        if is_other_printer(&self.cache.borrow().snapshot.endpoint, &snapshot.endpoint) {
            self.forget_printer(&printer);
        }
        let status = &snapshot.status;
        let ready = is_ready(snapshot);

        self.show_connection(&printer, snapshot, ready);
        self.follow_print(&window, snapshot, ready);
        self.watch_results(snapshot, ready);
        if ready && let Some(observer) = self.ready_observer.borrow().as_ref() {
            observer(snapshot);
        }
        self.prompt.follow(ready, status);
        self.status.sync_faults(&faults::standing(snapshot, self.spoolman_offline(snapshot)));
        self.show_job(&printer, snapshot);
        let lanes = self.lanes(snapshot);
        self.show_motion(&window, status, &lanes);
        self.show_devices(&printer, snapshot);
        let active_spool = spools::active_spool(&lanes).cloned();
        self.cache.borrow_mut().single_lane_spool = active_spool.clone().filter(|_| lanes.len() == 1);
        self.show_temperatures(&printer, snapshot, &lanes);
        self.history.show_pid(status);
        if self.history.needs_follow(status) {
            self.follow_pid("");
        }
        self.print_objects.show(&printer, &status.print_objects, status.motion.bed());
        if !ready {
            self.setup.cut_off();
        } else if !is_ready(&self.cache.borrow().snapshot) {
            self.query_changer_values(&window);
        }
        self.show_capabilities(&printer, snapshot);
        self.show_filament(&printer, snapshot, &lanes, active_spool.as_ref());

        self.cache.borrow_mut().snapshot = snapshot.clone();
        self.refresh_job_texts();
    }

    /// Another printer was chosen: what came from the previous one outside the snapshot (files, spools, updates, power
    /// devices, the host's network, console, messages, charts, waiting commands) is dropped; the new printer's arrives anew.
    fn forget_printer(&self, printer: &Printer) {
        *self.cache.borrow_mut() = Cache::default();
        *self.heater_watch.borrow_mut() = HeaterWatch::default();
        self.result_watcher.borrow_mut().reset();
        // The log notes each origin when it changes; the new printer's are noted anew.
        self.origins.borrow_mut().clear();
        self.mmu.forget();
        self.setup.forget();
        self.running_commands.borrow_mut().clear();
        self.show_running_command();
        self.history.close();
        self.console.clear();
        self.status.forget_printer();
        self.macros.forget_runs(printer);
        replace_rows(&self.power_devices, Vec::new());
        replace_rows(&self.updates, Vec::new());
        replace_rows(&self.host_interfaces, Vec::new());
        printer.set_updates_available(0);
        printer.set_updates_busy(false);
        self.show_file_rows();
        self.show_spool_rows();
        self.show_job_thumbnail();
        self.print_picture.borrow_mut().forget_printer();
        self.show_print_picture();
    }

    /// The connection to Moonraker, Klipper's state and who is logged in.
    fn show_connection(&self, printer: &Printer, snapshot: &Snapshot, ready: bool) {
        let status = &snapshot.status;
        printer.set_connection(connection_name(snapshot.connection).into());
        printer.set_klippy_state(status.klippy_state.as_str().into());
        printer.set_klippy_message(status.klippy_message.as_str().into());
        printer.set_klippy_headline(status.klippy_message.lines().next().unwrap_or_default().into());
        printer.set_endpoint(snapshot.endpoint.as_str().into());
        printer.set_ready(ready);
        printer.set_login_user(match &snapshot.access {
            Access::User(username) => username.as_str().into(),
            Access::Open | Access::ApiKey => SharedString::new(),
        });
        printer.set_api_key(snapshot.access == Access::ApiKey);
        printer.set_login_reason(snapshot.login_reason.as_deref().unwrap_or_default().into());
        if snapshot.connection != ConnectionState::LoginRequired {
            printer.set_login_error(SharedString::new());
        }
        self.show_certificate(printer, snapshot);
        let state = format!(
            "{} {} {}",
            connection_name(snapshot.connection),
            status.klippy_state.as_str(),
            status.job.state.as_str()
        );
        self.status.note_state(&state);
    }

    /// The certificate to decide on while Moonraker waits for it, and the one that is trusted while connected.
    fn show_certificate(&self, printer: &Printer, snapshot: &Snapshot) {
        let untrusted = snapshot.untrusted_certificate.as_ref();
        let fingerprint = untrusted.map_or_default(|certificate| certificate.fingerprint.to_string());
        printer.set_certificate_fingerprint(fingerprint.as_str().into());
        printer.set_certificate_fingerprint_lines(format::fingerprint_lines(&fingerprint).into());
        let before = untrusted.and_then(|certificate| certificate.trusted_before.as_ref());
        printer.set_certificate_before(
            before.map_or_default(|known| format::fingerprint_short(&known.to_string())).into(),
        );
        let trusted = snapshot.trusted_certificate.as_ref();
        printer.set_trusted_certificate(
            trusted.map_or_default(|known| format::fingerprint_short(&known.to_string())).into(),
        );
    }

    /// Klipper's print: its state, the first fact of a pause or an error for the status bar and the pause at a layer.
    /// The job the print page shows follows in [`Self::refresh_job_texts`].
    fn show_job(&self, printer: &Printer, snapshot: &Snapshot) {
        let status = &snapshot.status;
        printer.set_print_state(status.job.state.as_str().into());
        printer.set_activity(status.activity.as_str().into());
        let interruption = pause::interruption(status);
        printer.set_interruption_headline(interruption.as_ref().map_or_default(view::interruption_headline).into());
        let layer_pause = pause::layer_pause_offer(&snapshot.sources, status);
        printer.set_layer_pause_next(layer_pause.is_some_and(|offer| offer.next_layer));
        printer.set_layer_pause_at(layer_pause.is_some_and(|offer| offer.at_layer));
        printer.set_current_layer(layer_pause.map_or(0, |offer| offer.current_layer as i32));
        printer.set_total_layers(layer_pause.and_then(|offer| offer.total_layers).map_or(0, |total| total as i32));
        let plan = layer_pause.and_then(|offer| offer.plan);
        printer.set_layer_pause_plan_known(plan.is_some());
        printer.set_layer_pause_planned(view::planned_layer_pause(plan).into());
    }

    /// Position, speed, the z offset and what the extruder can do.
    fn show_motion(&self, window: &AppWindow, status: &PrinterStatus, lanes: &[Lane]) {
        let printer = window.global::<Printer>();
        let motion = &status.motion;
        let [x, y, z] = moves::shown_position(motion);
        printer.set_position_x(x as f32);
        printer.set_position_y(y as f32);
        printer.set_position_z(z as f32);
        printer.set_homed_x(motion.homed.x);
        printer.set_homed_y(motion.homed.y);
        printer.set_homed_z(motion.homed.z);
        printer.set_axes_area(axes_view::axes_area(motion, &status.job));
        replace_rows(&self.axis_entries, axes_view::axis_entries(motion));
        printer.set_z_offset(motion.homing_origin[2] as f32);
        printer.set_can_apply_z_offset(setup::can_apply_z_offset(status));
        printer.set_has_thermal_z(motion.thermal_z_adjust.is_some());
        printer.set_thermal_z(motion.thermal_z_adjust.unwrap_or_default() as f32);
        printer.set_speed_factor((motion.speed_factor * 100.0) as f32);
        printer.set_live_velocity(motion.live_velocity as f32);
        // Klipper's `motion_report.live_extruder_velocity` is the velocity of the active extruder (see
        // `ExtruderState::active_filament_diameter`), so its diameter counts.
        let spool = spools::active_spool_of_extruder(lanes, status.extruder.active_name());
        let diameter = estimates::filament_diameter(status.extruder.active_filament_diameter(), spool);
        let flow = estimates::volumetric_flow(motion.live_extruder_velocity, diameter);
        self.note_origin("volumetric flow", Some(flow.origin));
        printer.set_live_flow(flow.value as f32);
        printer.set_can_extrude(status.extruder.can_extrude);
        self.set_extrude_lengths(window, &status.extruder);
    }

    /// Light, fans, LEDs, the tuning values and the pending configuration.
    fn show_devices(&self, printer: &Printer, snapshot: &Snapshot) {
        let status = &snapshot.status;
        let main_led = light::main_led(&snapshot.sources, self.display_choices.borrow().light.as_deref(), &status.leds);
        printer.set_has_light(main_led.is_some());
        printer.set_light_name(main_led.map_or_default(|led| led.label.as_str()).into());
        printer.set_light_on(main_led.is_some_and(|led| led.on));
        replace_rows(&self.fans, fans_part_fan_first(&snapshot.tree, &status.fans).into_iter().map(fan_item).collect());
        replace_rows(&self.leds, status.leds.iter().map(led_item).collect());
        replace_rows(&self.led_effects, status.led_effects.iter().map(led_effect_item).collect());
        let tuning = tuning::values(status, &snapshot.sources.klipper.tuning);
        let (flow_factor, expert) = split_tuning(&tuning);
        printer.set_flow_factor(flow_factor.map_or_default(tuning_item));
        replace_rows(&self.tuning, expert.into_iter().map(tuning_item).collect());
        printer.set_save_config_pending(status.save_config_pending);
        printer.set_leveling_state(match status.leveling_applied {
            Some(true) => "applied".into(),
            Some(false) => "pending".into(),
            None => SharedString::new(),
        });
    }

    /// The readings of the status bar: nozzle, bed and the chamber chosen in the settings.
    fn show_bar_temperatures(
        &self,
        printer: &Printer,
        snapshot: &Snapshot,
        nozzle: Option<&Heater>,
        bed: Option<&Heater>,
    ) {
        let text = |heater: Option<&Heater>| {
            heater.map_or_default(|heater| format::bar_temperature(&BarReading::of_heater(heater)))
        };
        printer.set_nozzle_bar_text(text(nozzle).into());
        printer.set_bed_bar_text(text(bed).into());
        let choices = self.display_choices.borrow();
        let chamber = chamber::chamber(&snapshot.sources, choices.chamber.as_deref())
            .and_then(|object| chamber::reading(&snapshot.status, object));
        printer.set_has_chamber(chamber.is_some());
        printer.set_chamber_heating(chamber.is_some_and(|reading| reading.regulating));
        printer.set_chamber_bar_text(chamber.map_or_default(|reading| format::bar_temperature(&reading)).into());
    }

    /// Nozzle and bed, the heaters with the hint of the spools, and the sensors.
    fn show_temperatures(&self, printer: &Printer, snapshot: &Snapshot, lanes: &[Lane]) {
        let status = &snapshot.status;
        let head_rows = heads::head_rows(&snapshot.sources.klipper, &snapshot.tree, status, lanes);
        let head_nozzles = head_nozzles(&head_rows);
        let has_heads = !head_nozzles.is_empty();
        let nozzle_heater = snapshot.tree.selected_extruder(status.extruder.active_name());
        let nozzle = nozzle_heater.and_then(|object| status.heater(object));
        printer.set_nozzle_head(selected_head(&head_rows).unwrap_or_default().into());
        printer.set_nozzle_selected(!has_heads || nozzle_heater.is_some());
        printer.set_nozzle_temperature(nozzle.map_or(0.0, |heater| heater.temperature) as f32);
        printer.set_nozzle_target(nozzle.map_or(0.0, |heater| heater.target) as f32);
        let bed = status.heater(BED_HEATER);
        printer.set_has_bed(bed.is_some());
        printer.set_bed_target(bed.map_or(0.0, |heater| heater.target) as f32);
        self.show_bar_temperatures(printer, snapshot, nozzle, bed);
        let mut watch = self.heater_watch.borrow_mut();
        replace_rows(
            &self.heaters,
            heaters_by_head(&status.heaters, &head_nozzles)
                .into_iter()
                .map(|(heater, name)| {
                    let mut item = heater_item(heater, lanes, status, watch.limits(heater));
                    if let Some(name) = name {
                        item.label = name.into();
                    }
                    item
                })
                .collect(),
        );
        replace_rows(&self.sensors, status.sensors.iter().map(sensor_item).collect());
    }

    /// What the printer offers: leveling, probe, calibration, the filament macros, power devices, updates and macros.
    fn show_capabilities(&self, printer: &Printer, snapshot: &Snapshot) {
        let status = &snapshot.status;
        let klipper = &snapshot.sources.klipper;
        printer.set_can_quad_gantry_level(klipper.leveling == Some(Leveling::QuadGantry));
        printer.set_can_z_tilt(klipper.leveling == Some(Leveling::ZTilt));
        printer.set_has_probe(klipper.probe);
        self.calibration.show(printer, &status.calibration);
        self.show_setup(snapshot);
        let macros = match filament::handling(&snapshot.sources, status) {
            FilamentHandling::Macros(macros) => Some(macros),
            FilamentHandling::Mmu | FilamentHandling::None => None,
        };
        printer.set_has_load_macro(macros.is_some_and(|macros| macros.load));
        printer.set_has_unload_macro(macros.is_some_and(|macros| macros.unload));
        printer.set_has_power(snapshot.sources.moonraker.power);
        printer.set_has_update_manager(snapshot.sources.moonraker.update_manager);
        self.macros.show(
            printer,
            &klipper.macros,
            &klipper.macro_details,
            snapshot.connection == ConnectionState::Connected,
        );
    }

    /// The filament: sensors, the MMU, the job's file compared with it and the spool in use.
    fn show_filament(&self, printer: &Printer, snapshot: &Snapshot, lanes: &[Lane], active_spool: Option<&Spool>) {
        let status = &snapshot.status;
        let sensors: Vec<FilamentSensorItem> = filament::printer_sensors(status).map(filament_sensor_item).collect();
        printer.set_filament_sensor_runout(filament::printer_runout(status));
        replace_rows(&self.filament_sensors, sensors);
        self.path_sensors.show(&filament::path_sensor_groups(status));
        self.cache.borrow_mut().prepared.follow_job(&status.job);
        let heads = heads::head_rows(&snapshot.sources.klipper, &snapshot.tree, status, lanes);
        self.show_job_matches(printer, snapshot, lanes, &heads);
        let spoolman = SpoolmanLine {
            configured: snapshot.sources.moonraker.spoolman,
            offline: self.spoolman_offline(snapshot),
            pending_reports: self.cache.borrow().spoolman.pending_reports,
        };
        let nozzle = spools::active_spool_temperature(lanes, status);
        self.spools.show_active(printer, &spoolman, active_spool, nozzle);
        printer.set_spool_tool(spool_tool(lanes));
        printer.set_spool_target(spool_in_use_target(lanes).into());
        self.show_heads(printer, snapshot, lanes, &heads);
    }

    /// The head level of the Filament page: the heads and the deviations of the tool changer; nothing without heads.
    fn show_heads(&self, printer: &Printer, snapshot: &Snapshot, lanes: &[Lane], rows: &[HeadRow]) {
        let status = &snapshot.status;
        let spool = self.spool_context(snapshot, lanes);
        let heads = rows.iter().enumerate().map(|(index, row)| {
            let mut item = head_item(row, status, &spool.active);
            if let Some(shown) = self.heads.row_data(index) {
                item.path = keeping_parts(item.path, &shown.path);
            }
            item
        });
        replace_rows(&self.heads, heads.collect());
        self.mmu.show_pages(status, lanes, rows);
        let mounted: Vec<i32> = (0..rows.len()).filter(|&row| rows[row].mounted).map(|row| row as i32).collect();
        replace_rows(&self.mounted_heads, mounted);
        printer.set_lane_word(view::lane_word(snapshot.tree.lane_word()));
        let changer = status.toolchanger.as_ref();
        let (kind, selected, detected) = match heads::changer_note(status) {
            Some(ChangerNote::Uninitialized) => ("uninitialized", String::new(), String::new()),
            Some(ChangerNote::Error) => ("error", String::new(), String::new()),
            Some(ChangerNote::Mismatch { selected, detected }) => ("mismatch", selected, detected),
            Some(ChangerNote::ExtruderMismatch { mounted, extruder }) => ("extruder", mounted, extruder),
            None => ("", String::new(), String::new()),
        };
        printer.set_changer_note(kind.into());
        printer.set_changer_selected(selected.into());
        printer.set_changer_detected(detected.into());
        printer.set_changer_ready(changer.is_none_or(ToolchangerStatus::accepts_tool_change));
        printer.set_has_drop(heads::drop_command(&snapshot.sources.klipper, status).is_some());
        printer.set_has_toolchanger(changer.is_some());
        printer.set_changer_status(changer.map_or("", |changer| changer.status.as_str()).into());
        printer.set_changer_initialize_on(changer.map_or("", |changer| changer.initialize_on.as_str()).into());
        let head_name = |number: Option<usize>| number.map_or_else(String::new, |number| format!("T{number}"));
        printer.set_changer_head(head_name(changer.and_then(|changer| changer.selected)).into());
        printer.set_changer_head_detected(head_name(changer.and_then(|changer| changer.detected)).into());
    }

    /// Logs which source a derived value comes from when it changes; `None` means no source has a value.
    fn note_origin(&self, value: &'static str, origin: Option<&'static str>) {
        let origin = origin.unwrap_or("none");
        if self.origins.borrow_mut().insert(value, origin) != Some(origin) {
            log::debug!("{value}: {origin}");
        }
    }

    /// Once a second: the clock and job times; an open history is asked for anew every few seconds, as Moonraker
    /// does not report changes of its temperature store.
    pub fn tick(&self) {
        self.refresh_job_texts();
        if self.history.refresh_due() {
            self.service.query(Query::TemperatureHistory);
        }
    }

    /// Opens the temperature history of a heater or sensor and asks Moonraker for the stored minutes.
    pub fn open_history(&self, object: &str) {
        self.history.open(object, &self.cache.borrow().snapshot.status);
        self.show_pid_runs();
        self.service.query(Query::TemperatureHistory);
    }

    pub fn close_history(&self) {
        self.history.close();
    }

    /// The chart changed shape: its lines are drawn for the old one until they are drawn again.
    pub fn redraw_history(&self) {
        self.history.redraw(&self.cache.borrow().snapshot.status);
    }

    /// The Heaters helper shows a heater (empty: the one chosen there, else the one before, else the first): its history is shown there, not in the
    /// dialog.
    pub fn follow_pid(&self, object: &str) {
        let chosen = self.window.upgrade().and_then(|window| SetupView::heater_in_view(&window));
        let object = if object.is_empty() { chosen.as_deref().unwrap_or_default() } else { object };
        if self.history.follow(object, &self.cache.borrow().snapshot.status) {
            self.show_pid_runs();
            self.service.query(Query::TemperatureHistory);
        }
    }

    /// The Heaters helper is gone.
    pub fn unfollow_pid(&self) {
        self.history.unfollow();
    }

    /// The job the print page shows (Klipper's, or one Klipper lost) with its texts; also called every second by the
    /// clock timer for the times.
    pub fn refresh_job_texts(&self) {
        let Some(window) = self.window.upgrade() else { return };
        let printer = window.global::<Printer>();
        let now = Local::now();
        printer.set_clock(format::clock(now).into());
        let cache = self.cache.borrow();
        let status = &cache.snapshot.status;
        let shown = shown_job(&cache);
        let job = &shown.job;
        printer.set_job_state(job.state.as_str().into());
        printer.set_filename(job.filename.as_str().into());
        printer.set_display_message(status.job.display_message.trim().into());
        printer.set_progress(job.progress as f32);
        printer.set_progress_known(shown.progress_known);
        let metadata = cache.files.catalog.metadata(&job.filename);
        let texts =
            view::job_texts(job, metadata, cache.files.catalog.last_print(&job.filename), job_spool(&cache, job), now);
        printer.set_job_name(texts.name.into());
        printer.set_elapsed(texts.elapsed.into());
        printer.set_remaining(texts.remaining.into());
        printer.set_eta(texts.eta.into());
        printer.set_layers(texts.layers.into());
        printer.set_print_heights(texts.heights.into());
        printer.set_filament(texts.filament.into());
        printer.set_paused_since(texts.paused_since.into());
        printer.set_ended(view::ended_text(job, cache.newest_job.as_ref(), now).into());
        let notice = self.prompt.carried(status);
        printer.set_interruption_rest(interruption_rest(status, &shown, &notice).into());
        let timers = view::pause_timer_texts(&pause::pause_timers(status), std::time::Instant::now());
        printer.set_pause_heater_off_in(timers.heater_off.into());
        printer.set_pause_idle_timeout_in(timers.idle_timeout.into());
        if let Some(origin) = texts.expectation_origin {
            self.note_origin("print time expectation", Some(origin));
        }
        let shown_changed = cache.shown_filename != job.filename;
        let needs_details = metadata.is_none() && !job.filename.is_empty() && job.filename != status.job.filename;
        let filename = job.filename.clone();
        drop(cache);
        if shown_changed {
            self.cache.borrow_mut().shown_filename.clone_from(&filename);
            self.show_job_thumbnail();
            self.show_print_picture();
            // Klipper's job has its details loaded by the service; a lost one is only in the history.
            if needs_details {
                self.service.query(Query::FileDetails { filename });
            }
        }
    }

    /// The update manager's entry of that section name, as of its last status.
    pub fn update_info(&self, name: &str) -> Option<UpdateInfo> {
        self.cache.borrow().updates.iter().find(|update| update.name == name).cloned()
    }

    pub fn handle_event(&self, event: Event) {
        match event {
            Event::Files(files) => self.show_files(files),
            Event::FileMetadata(metadata) => self.store_metadata(*metadata),
            // Nothing to show; the next file list asks again.
            Event::FileWithoutMetadata { .. } => {}
            Event::PrintHistory(history) => self.store_history(history),
            Event::Thumbnail { filename, image, is_own } => self.store_thumbnail(&filename, &image, is_own),
            Event::TemperatureHistory(store) => self.history.store(store, &self.cache.borrow().snapshot.status),
            Event::PowerDevices(devices) => replace_rows(&self.power_devices, devices.iter().map(power_item).collect()),
            Event::Updates(updates) => {
                self.cache.borrow_mut().updates.clone_from(&updates);
                replace_rows(&self.updates, updates.iter().map(update_item).collect());
                if let Some(window) = self.window.upgrade() {
                    let available = updates.iter().filter(|update| update.has_update()).count();
                    window.global::<Printer>().set_updates_available(available as i32);
                }
                if let Some(observer) = self.updates_observer.borrow().as_ref() {
                    observer();
                }
            }
            Event::UpdateManagerBusy(busy) => {
                if let Some(window) = self.window.upgrade() {
                    window.global::<Printer>().set_updates_busy(busy);
                }
            }
            Event::ConsoleHistory(lines) => {
                self.console.show_history(&lines);
                self.show_console_jump();
                let changed = self.prompt.show_history(&lines, &self.cache.borrow().snapshot.status);
                if changed {
                    // A covered prompt carries lines onto the print page.
                    self.refresh_job_texts();
                }
            }
            Event::ConsoleLine(line) => {
                if let Some(observer) = self.console_observer.borrow().as_ref() {
                    observer(&line);
                }
                self.console.push(&line);
                let on_run_card = self.macros.add_line(&line);
                // A run of another gear is not on the screen, so its lines stay unseen.
                let in_setup_output =
                    self.macros.any_running(&self.setup.output_macros()) && self.setup_run().is_some();
                self.show_setup_output();
                let changed = self
                    .prompt
                    .push(&line, &self.cache.borrow().snapshot.status, |prompt| self.macros.prompt_origin(prompt));
                if changed {
                    self.keep_hub_reset();
                    self.refresh_job_texts();
                }
                if line.kind == ConsoleKind::Response {
                    let in_open_step = in_setup_output && self.routines_tab_visible(RoutinesTab::Setup);
                    let seen = (on_run_card && self.run_card_visible()) || in_open_step;
                    let list_only = self.is_printing() || in_open_step;
                    self.status.console_response(&line, list_only, seen, self.running_routine());
                }
            }
            Event::Spoolman(state) => self.store_spoolman(*state),
            Event::SpoolList(spools) => self.store_spool_list(spools),
            Event::SpoolmanChanged => {
                self.service.query(Query::Spoolman);
                self.service.query(Query::SpoolList);
            }
            Event::HostNetwork(interfaces) => {
                replace_rows(&self.host_interfaces, interfaces.iter().map(host_interface_item).collect());
            }
            Event::CommandFailed { command, error } => {
                let message = error.to_string();
                let shown = format!("{}: {message}", command_name(&command));
                let seen = matches!(&command, Command::RunMacro { name } if self.macros.is_selected(name))
                    && self.run_card_visible();
                self.status.command_failed(&shown, &message, seen, self.routine_of(&command));
                if self.setup.command_refused(&command) {
                    self.show_setup(&self.snapshot());
                }
            }
            Event::LoginFailed(message) => {
                if let Some(window) = self.window.upgrade() {
                    window.global::<Printer>().set_login_error(message.into());
                }
            }
            Event::CommandRunning { id, command, script_line } => {
                let label = running_label(&command, script_line.as_deref());
                self.running_commands.borrow_mut().push((id, command, label));
                self.show_running_command();
            }
            Event::CommandFinished { id } => {
                self.running_commands.borrow_mut().retain(|(running, ..)| *running != id);
                self.show_running_command();
            }
            Event::MacroRunStarted { id, script, time } => {
                if macro_name(&script).eq_ignore_ascii_case(afc::CALIBRATE) {
                    self.setup.set_hub_reset(None);
                }
                if let Some(window) = self.window.upgrade() {
                    self.macros.run_started(&window.global::<Printer>(), id, &script, time);
                }
                self.show_setup_output();
            }
            Event::MacroRunEnded { id, error, time, status } => {
                let Some(window) = self.window.upgrade() else { return };
                if let Some(run) = self.macros.run_ended(&window.global::<Printer>(), id, error, time, status) {
                    self.note_console_result(&run);
                    self.end_calibration_prompt(&run);
                }
            }
        }
    }

    /// The dialog of a failed calibration stays hidden, so the setup step offers its reset.
    fn keep_hub_reset(&self) {
        if let Some(reset) = self.prompt.own_calibration().as_ref().and_then(hub_reset) {
            self.setup.set_hub_reset(Some(reset));
            self.show_setup(&self.snapshot());
        }
    }

    /// AFC's dialog after a calibration from here was not shown; closed once the run is over, it goes from the other
    /// clients as well.
    fn end_calibration_prompt(&self, run: &MacroRun) {
        if run.name.eq_ignore_ascii_case(afc::CALIBRATE) && self.prompt.own_calibration().is_some() {
            self.close_prompt();
        }
    }

    /// The status bar shows the newest command that is still waiting for its answer.
    fn show_running_command(&self) {
        let Some(window) = self.window.upgrade() else { return };
        let newest = self.running_commands.borrow().last().map_or_default(|(_, _, label)| label.clone());
        window.global::<Printer>().set_running_command(newest.into());
        self.show_pid_runs();
    }

    /// The dialog of a heater knows that this display's `PID_CALIBRATE` for it has not been answered yet.
    fn show_pid_runs(&self) {
        let runs = self.running_commands.borrow();
        let tunings = runs.iter().filter_map(|(_, command, _)| match command {
            Command::PidCalibrate { heater, target } => Some((heater.as_str(), *target)),
            _ => None,
        });
        self.history.set_pid_runs(tunings, &self.cache.borrow().snapshot.status);
    }

    /// Hides or shows the temperature reports in the console; the history is read again so that it follows.
    pub fn set_hide_temperature_reports(&self, hide: bool) {
        if self.console.set_hide_temperature_reports(hide) {
            self.service.query(Query::ConsoleHistory);
        }
    }

    /// Applies the hidden macros from the settings.
    pub fn set_hidden_macros(&self, hidden: Vec<String>) {
        let Some(window) = self.window.upgrade() else { return };
        self.macros.set_hidden(&window.global::<Printer>(), hidden);
    }

    /// Takes the light and the chamber chosen in the settings of the printer in use; they show with the next snapshot
    /// (see [`Self::show_again`]). Returns whether they changed.
    pub fn set_display_choices(&self, choices: DisplayChoices) -> bool {
        let changed = *self.display_choices.borrow() != choices;
        *self.display_choices.borrow_mut() = choices;
        changed
    }

    /// Shows the last snapshot again, after a setting changed what it shows.
    pub fn show_again(&self) {
        let snapshot = self.snapshot();
        self.apply_snapshot(&snapshot);
    }

    /// Switches the main light the settings chose on or off.
    pub fn toggle_light(&self) {
        let snapshot = self.snapshot();
        let choices = self.display_choices.borrow();
        if let Some(light) = light::main_light(&snapshot.sources, choices.light.as_deref()) {
            self.service.send(Command::ToggleLight { light: light.to_owned() });
        }
    }

    /// The last setup results of the printer at `endpoint`, from the settings; only that printer's statuses are
    /// watched for new ones.
    pub fn set_setup_results(&self, endpoint: &str, results: SetupResults) {
        *self.setup_results.borrow_mut() = (endpoint.to_owned(), results);
        self.result_watcher.borrow_mut().reset();
        self.show_again();
    }

    /// Called with the printer's address and all its setup results whenever a new result was noticed.
    pub fn on_setup_results(&self, handler: impl Fn(&str, &SetupResults) + 'static) {
        *self.results_observer.borrow_mut() = Some(Box::new(handler));
    }

    /// Notices what a setup step found from this status, as long as it is the printer the results belong to.
    fn watch_results(&self, snapshot: &Snapshot, ready: bool) {
        let mut watcher = self.result_watcher.borrow_mut();
        if !ready || snapshot.endpoint != self.setup_results.borrow().0 {
            watcher.reset();
            return;
        }
        let found = watcher.observe(&snapshot.sources.klipper, &snapshot.status, unix_now());
        if found.is_empty() {
            return;
        }
        drop(watcher);
        let results = {
            let mut stored = self.setup_results.borrow_mut();
            stored.1.0.extend(found);
            stored.1.clone()
        };
        if let Some(observer) = self.results_observer.borrow().as_ref() {
            observer(&snapshot.endpoint, &results);
        }
    }

    /// A setup script finished: it gives a measurement of a gear, or its console answer is a step's result (rotation
    /// distance, resonances), kept like the results noticed in the status, for the printer the results belong to.
    fn note_console_result(&self, run: &MacroRun) {
        let snapshot = self.snapshot();
        if snapshot.endpoint != self.setup_results.borrow().0 {
            return;
        }
        if self.setup.run_finished(run) {
            self.show_setup(&snapshot);
        }
        let Some((key, result)) = run_result(run, &self.setup_results.borrow().1, unix_now()) else { return };
        self.setup.result_arrived(&key);
        let results = {
            let mut stored = self.setup_results.borrow_mut();
            stored.1.0.insert(key, result);
            stored.1.clone()
        };
        if let Some(observer) = self.results_observer.borrow().as_ref() {
            observer(&snapshot.endpoint, &results);
        }
        self.show_setup(&snapshot);
    }

    fn show_setup(&self, snapshot: &Snapshot) {
        let Some(window) = self.window.upgrade() else { return };
        self.setup.show(&window, &snapshot.sources.klipper, &snapshot.status, &self.setup_results.borrow().1);
        self.show_setup_output();
    }

    /// A print event of the printer shown leads to the print page ([`is_print_event`]). A state seen first, after
    /// connecting, a Klipper restart or a switch of printers, is none.
    fn follow_print(&self, window: &AppWindow, snapshot: &Snapshot, ready: bool) {
        let now = ready.then(|| (snapshot.endpoint.clone(), snapshot.status.job.state));
        let before = self.followed_print.replace(now.clone());
        if let (Some((endpoint_before, before)), Some((endpoint, now))) = (before, now)
            && endpoint_before == endpoint
            && is_print_event(before, now)
        {
            log::info!("print {before:?} -> {now:?}: showing the print page");
            window.global::<Navigation>().invoke_follow_print();
        }
    }

    /// The open setup step shows the newest run of its scripts.
    fn show_setup_output(&self) {
        let Some(window) = self.window.upgrade() else { return };
        self.setup.show_run(&window.global::<Printer>(), self.setup_run().as_ref());
    }

    /// The newest run of the open setup step, if it is one the step shows.
    fn setup_run(&self) -> Option<MacroRun> {
        self.macros.newest_run(&self.setup.output_macros()).filter(|run| self.setup.shows_run(run))
    }

    /// The open setup step's last run leads into the console: its command's row is marked once the history arrived.
    pub fn show_setup_run_in_console(&self) {
        let Some(window) = self.window.upgrade() else { return };
        // A new target even when it is the row of the last jump, so that the console scrolls to it again.
        window.global::<Printer>().set_console_target(-1);
        match self.setup_run() {
            Some(run) => self.console.jump_to(run.started, run.script.lines().next().map(str::to_owned)),
            None => window.global::<Navigation>().invoke_highlight_done(),
        }
    }

    /// The tab chose a helper, step or target: shows it, and the Heaters helper follows its heater.
    pub fn setup_chosen(&self) {
        self.show_setup(&self.snapshot());
        if let Some(object) = self.window.upgrade().and_then(|window| SetupView::heater_in_view(&window)) {
            self.follow_pid(&object);
        }
        if let Some(window) = self.window.upgrade() {
            self.query_changer_values(&window);
        }
    }

    /// Asks for what the filament changer saved, if the open helper shows it: the subscription does not tell it.
    fn query_changer_values(&self, window: &AppWindow) {
        if SetupView::changer_values_in_view(window) {
            self.service.query(Query::ChangerCalibration);
        }
    }

    /// A number entered at the open setup step: kept, and the step shown with it.
    pub fn setup_input(&self, key: &str, value: f64) {
        let speed = self.window.upgrade().and_then(|window| self.setup.set_input(&window, key, value));
        if let (Some(speed), Some(observer)) = (speed, self.speed_observer.borrow().as_ref()) {
            observer(speed);
        }
        self.show_setup(&self.snapshot());
    }

    /// The speed to measure a rotation distance with, as the settings keep it.
    pub fn set_measure_speed(&self, speed: Option<f64>) {
        self.setup.set_measure_speed(speed);
    }

    /// Called with the speed whenever one is chosen.
    pub fn on_measure_speed(&self, handler: impl Fn(f64) + 'static) {
        *self.speed_observer.borrow_mut() = Some(Box::new(handler));
    }

    /// A measurement of the open setup step is deleted.
    pub fn setup_remove_measurement(&self, id: i32) {
        if let Some(window) = self.window.upgrade() {
            self.setup.remove_measurement(&window, id);
        }
        self.show_setup(&self.snapshot());
    }

    /// The command behind a button of the open setup step, if it may run now.
    pub fn setup_action(&self, key: &str) -> Option<Command> {
        let window = self.window.upgrade()?;
        let snapshot = self.snapshot();
        let results = &self.setup_results.borrow().1;
        let command = self.setup.action_command(&window, &snapshot.sources.klipper, &snapshot.status, results, key);
        // What was sent may lock the buttons until its answer.
        self.setup.show(&window, &snapshot.sources.klipper, &snapshot.status, results);
        command
    }

    /// A message leads to a helper, step and target: `helper/step/target`.
    pub fn open_setup(&self, name: &str) {
        if let Some(window) = self.window.upgrade() {
            self.setup.open(&window, name);
        }
        self.setup_chosen();
    }

    /// Called with every snapshot of a ready printer, so the settings can note what was found on it once.
    pub fn on_printer_ready(&self, handler: impl Fn(&Snapshot) + 'static) {
        *self.ready_observer.borrow_mut() = Some(Box::new(handler));
    }

    /// Called with every snapshot after it is shown (the screen standby reads the printer from it).
    pub fn on_snapshot(&self, handler: impl Fn(&Snapshot) + 'static) {
        *self.snapshot_observer.borrow_mut() = Some(Box::new(handler));
    }

    /// Called after every new status of the update manager ([`Self::update_info`] already has it).
    pub fn on_updates(&self, handler: impl Fn() + 'static) {
        *self.updates_observer.borrow_mut() = Some(Box::new(handler));
    }

    /// Called with every console line that arrives live, not with the history loaded at the start.
    pub fn on_console_line(&self, handler: impl Fn(&ConsoleLine) + 'static) {
        *self.console_observer.borrow_mut() = Some(Box::new(handler));
    }

    /// Called with the printer's macros after a connection, so the settings can forget vanished ones.
    pub fn on_macros_loaded(&self, handler: impl Fn(&[String]) + 'static) {
        self.macros.on_loaded(handler);
    }

    /// How each tool of the job's file (the prepared one, else the printer's) fits the filament it would print with;
    /// empty without file or metadata.
    fn job_matches(&self, snapshot: &Snapshot, lanes: &[Lane]) -> Vec<ToolMatch> {
        let status = &snapshot.status;
        let cache = self.cache.borrow();
        cache
            .prepared
            .job_file(&status.job)
            .and_then(|file| cache.files.catalog.metadata(file))
            .map_or_default(|metadata| filament_match::match_tools(metadata, status, lanes, &snapshot.sources.klipper))
    }

    /// The file of the print page's job: the prepared one, else the printer's; empty for none.
    fn job_file(&self, status: &PrinterStatus) -> String {
        self.cache.borrow().prepared.job_file(&status.job).unwrap_or_default().to_owned()
    }

    /// The MMU and the prepared file with how the job's file fits; the comparison is made once for both.
    fn show_job_matches(&self, printer: &Printer, snapshot: &Snapshot, lanes: &[Lane], heads: &[HeadRow]) {
        let status = &snapshot.status;
        let matches = self.job_matches(snapshot, lanes);
        let file = JobFile {
            name: format::job_name(&self.job_file(status)),
            matches: &matches,
            klipper: &snapshot.sources.klipper,
        };
        self.mmu.show(printer, status, lanes, heads, &file, &self.spool_context(snapshot, lanes));
        if let Some(mmu) = status.happy_hare() {
            self.note_origin("MMU flow rate", mmu.flow_rate.map(|rate| rate.origin));
        }
        self.show_prepared(printer, &matches, status, lanes);
        self.show_print_lanes(printer, snapshot, &matches, lanes);
        self.order_print_picture(snapshot, lanes);
        self.show_print_picture();
    }

    /// The prepared file with its facts and how its tools fit, for the print page; all empty without one.
    fn show_prepared(&self, printer: &Printer, matches: &[ToolMatch], status: &PrinterStatus, lanes: &[Lane]) {
        let (path, row, hints) = {
            let cache = self.cache.borrow();
            let path = cache.prepared.path().unwrap_or_default().to_owned();
            let row =
                cache.files.catalog.position(&path).map(|index| cache.files.row(&cache.files.catalog.entries()[index]));
            let hints = cache.files.catalog.metadata(&path).map_or_else(Vec::new, |metadata| {
                print_hints::print_hints(metadata, status, &print_hints::file_extruders(matches, lanes))
            });
            (path, row, view::prepared_hints(&hints))
        };
        replace_rows(&self.prepared_hints, hints.lines.into_iter().map(SharedString::from).collect());
        printer.set_prepared_nozzle_differs(hints.nozzle_differs);
        printer.set_prepared_temperature_differs(hints.temperature_differs);
        printer.set_prepared_path(path.into());
        printer.set_prepared(row.unwrap_or_default());
    }

    /// The filaments on the print page: of the prepared file, else of the job.
    fn show_print_lanes(&self, printer: &Printer, snapshot: &Snapshot, matches: &[ToolMatch], lanes: &[Lane]) {
        let status = &snapshot.status;
        let cache = self.cache.borrow();
        let has_spoolman = snapshot.sources.moonraker.spoolman;
        let sources = FilamentSources {
            has_gates: status.happy_hare().is_some(),
            has_lanes: printer.get_has_lanes(),
            has_spoolman,
        };
        if cache.prepared.path().is_some() && !status.job.state.is_active() {
            self.mmu.show_prepared_lanes(matches, status, lanes, sources);
            printer.set_prepared_summary(print_lanes::prepared_summary(matches, sources).into());
            printer.set_prepared_verdict(view::combined_verdict(matches.iter().map(|found| &found.verdict)).into());
            return;
        }
        let shown = shown_job(&cache);
        if shown.job.filename.is_empty() {
            self.mmu.show_no_print_lanes();
            return;
        }
        let single = (has_spoolman && spools::spool_at_extruder(status, lanes)).then(|| {
            let job = &shown.job;
            let metadata = cache.files.catalog.metadata(&job.filename).filter(|_| job.state.is_active());
            let needed = estimates::filament_grams_left(job, metadata, job_spool(&cache, job));
            print_lanes::single_spool(spools::active_spool(lanes), needed)
        });
        self.mmu.show_job_lanes(status, lanes, single);
    }

    /// Prepares the file at `path` as the job of the print page; an empty path drops the prepared file.
    pub fn prepare_file(&self, path: &str) {
        self.cache.borrow_mut().prepared.prepare(path);
        self.refresh_job_matches();
    }

    /// The Clear tile: drops the prepared file if there is one, else takes the ended job off the print page.
    pub fn clear_print(&self) {
        if self.cache.borrow().prepared.path().is_some() {
            self.prepare_file("");
            return;
        }
        let clearing = {
            let cache = self.cache.borrow();
            job_end::clearing(&shown_job(&cache), cache.newest_job.as_ref())
        };
        match clearing {
            Some(Clearing::Reset) => self.service.send(Command::ClearPrint),
            Some(Clearing::Forget(job)) => {
                self.cache.borrow_mut().cleared_job = Some(job);
                self.refresh_job_texts();
            }
            None => {}
        }
    }

    /// The lane of the tile in `row` of the Gates tab.
    pub fn lane_id(&self, row: usize) -> Option<LaneId> {
        self.mmu.lane_id(row)
    }

    /// The row of the lane's tile on the Gates tab; -1 without tile.
    pub fn lane_row(&self, lane: &LaneId) -> i32 {
        self.mmu.row_of(lane)
    }

    /// The load path card shows `lane` from now on (a tap on its tile).
    pub fn show_lane(&self, lane: LaneId) {
        self.mmu.remember_lane(lane);
        self.refresh_job_matches();
    }

    /// The comparisons with the job's file again, after the file, its metadata or its thumbnail changed.
    fn refresh_job_matches(&self) {
        let Some(window) = self.window.upgrade() else { return };
        let snapshot = self.snapshot();
        let lanes = self.lanes(&snapshot);
        let heads = heads::head_rows(&snapshot.sources.klipper, &snapshot.tree, &snapshot.status, &lanes);
        self.show_job_matches(&window.global::<Printer>(), &snapshot, &lanes, &heads);
    }

    /// A macro was chosen on the Actions › Macros tab.
    pub fn select_macro(&self, name: &str) {
        let Some(window) = self.window.upgrade() else { return };
        self.macros.select(&window.global::<Printer>(), name);
    }

    /// Whether the run card of the chosen macro is on the screen: what it shows counts as seen.
    fn run_card_visible(&self) -> bool {
        self.routines_tab_visible(RoutinesTab::Macros)
    }

    /// Whether this tab of Routines is on the screen; the open setup step shows its run's lines there.
    fn routines_tab_visible(&self, tab: RoutinesTab) -> bool {
        let Some(window) = self.window.upgrade() else { return false };
        let navigation = window.global::<Navigation>();
        navigation.get_page() == Page::Routines
            && navigation.get_routines_tab() == tab
            && !window.global::<Backlight>().get_off()
    }

    /// Whether the macro takes parameters, so the form has to come before it runs.
    pub fn macro_has_params(&self, name: &str) -> bool {
        self.macros.has_params(name)
    }

    /// Fills the form with the parameters of a macro; empty values are left to Klipper's defaults.
    pub fn open_macro_form(&self, name: &str) {
        let Some(window) = self.window.upgrade() else { return };
        self.macros.open_form(&window.global::<Printer>(), name);
    }

    /// Sets one parameter of the open form.
    pub fn set_macro_param(&self, index: usize, value: &str) {
        // The entry dialog refuses such values first (`macro-param-refusal`).
        if let Err(error) = self.macros.set_param(index, value) {
            log::warn!("macro parameter refused: {error}");
        }
    }

    /// The command for the open form, e.g. `PARK Z=20`.
    pub fn macro_form_script(&self) -> String {
        self.macros.form_script()
    }

    /// The cross of the macro prompt: the dialog closes and Klipper learns that (`prompt_end`).
    pub fn close_prompt(&self) {
        self.prompt.close(&self.cache.borrow().snapshot.status);
        self.service.send(Command::RunGcode { script: CLOSE_PROMPT_GCODE.to_owned() });
    }

    /// Empties the shown log only; the history on the printer stays and returns on the next load.
    pub fn clear_console(&self) {
        self.console.clear();
    }

    /// A notice about the printer; it goes when another printer is chosen.
    pub fn show_notice(&self, text: &str, is_error: bool) {
        self.status.notice(text, is_error);
    }

    /// A notice about this display itself: its network, its settings, an app update.
    pub fn show_display_notice(&self, text: &str, is_error: bool) {
        self.status.display_notice(text, is_error);
    }

    fn is_printing(&self) -> bool {
        self.cache.borrow().snapshot.status.job.state.is_active()
    }

    pub fn open_messages(&self) {
        self.status.open_list();
    }

    pub fn close_messages(&self) {
        self.status.close_list();
    }

    /// A touch or key on the lit display.
    pub fn note_input(&self) {
        self.status.see_standing();
    }

    pub fn clear_messages(&self) {
        self.status.clear();
    }

    /// A message leads into the console: its row is marked once the console's history has arrived.
    pub fn show_message_in_console(&self, id: &str) {
        let Some(window) = self.window.upgrade() else { return };
        // A new target even when it is the row of the last jump, so that the console scrolls to it again.
        window.global::<Printer>().set_console_target(-1);
        match id.parse().ok().and_then(|id| self.status.console_anchor(id)) {
            Some((time, text)) => self.console.jump_to(time, text),
            None => window.global::<Navigation>().invoke_highlight_done(),
        }
    }

    /// Marks the row a message led to. A row only near in time does not light up: the jump ends there.
    fn show_console_jump(&self) {
        let Some(row) = self.console.take_jump() else { return };
        let Some(window) = self.window.upgrade() else { return };
        let printer = window.global::<Printer>();
        printer.set_console_target(i32::try_from(row.index).unwrap_or(i32::MAX));
        printer.set_console_target_exact(row.exact);
        if !row.exact {
            window.global::<Navigation>().invoke_highlight_done();
        }
    }

    /// [`routine_of`] for the printer shown now.
    fn routine_of(&self, command: &Command) -> Option<Routine> {
        let snapshot = &self.cache.borrow().snapshot;
        routine_of(command, snapshot.status.calibration.mode.as_ref(), &snapshot.sources.klipper)
    }

    /// The routine of this display that waits for its answer, newest first: what Klipper says now belongs to it.
    fn running_routine(&self) -> Option<Routine> {
        self.running_commands.borrow().iter().rev().find_map(|(_, command, _)| self.routine_of(command))
    }

    /// Moonraker is configured for Spoolman and reported that it does not reach it.
    fn spoolman_offline(&self, snapshot: &Snapshot) -> bool {
        let cache = self.cache.borrow();
        snapshot.sources.moonraker.spoolman && cache.spoolman_known && !cache.spoolman.connected
    }

    /// Whether Spoolman is configured and the spool Moonraker books on is not the one of the lane in use.
    fn spool_context(&self, snapshot: &Snapshot, lanes: &[Lane]) -> SpoolContext {
        let cache = self.cache.borrow();
        let mismatch = active_spool_mismatch(&snapshot.status, lanes, &cache.spoolman);
        SpoolContext {
            spoolman_configured: snapshot.sources.moonraker.spoolman,
            active: active_spool_note(mismatch, &cache.spoolman),
        }
    }

    fn lanes(&self, snapshot: &Snapshot) -> Vec<Lane> {
        snapshot.tree.lanes(&self.cache.borrow().spoolman)
    }

    fn store_spoolman(&self, state: SpoolmanState) {
        {
            let mut cache = self.cache.borrow_mut();
            cache.files.catalog.store_spools(state.spools.values().cloned());
            cache.spoolman = state;
            cache.spoolman_known = true;
        }
        let snapshot = self.cache.borrow().snapshot.clone();
        self.apply_snapshot(&snapshot);
        self.show_spool_rows();
        self.show_file_rows();
    }

    fn store_spool_list(&self, spools: Vec<Spool>) {
        {
            let mut cache = self.cache.borrow_mut();
            cache.files.catalog.store_spools(spools.iter().cloned());
            cache.spool_list = spools;
        }
        self.show_spool_rows();
        self.show_file_rows();
    }

    fn show_spool_rows(&self) {
        let Some(window) = self.window.upgrade() else { return };
        let snapshot = self.snapshot();
        let lanes = self.lanes(&snapshot);
        self.spools.show_rows(&window.global::<Printer>(), &self.cache.borrow().spool_list, &lanes);
    }

    /// Asks for the spools of the picker, and for the state, which the picker shows the places from.
    pub fn load_spools(&self) {
        if let Some(window) = self.window.upgrade() {
            self.spools.show_loading_if_empty(&window.global::<Printer>());
        }
        self.service.query(Query::Spoolman);
        self.service.query(Query::SpoolList);
    }

    /// Heats to what the spool in use recommends; the bed keeps its target if Spoolman has no temperature for it.
    pub fn apply_spool_preset(&self) {
        let snapshot = self.snapshot();
        let lanes = self.lanes(&snapshot);
        if let Some(preset) = spools::preset(&lanes, &snapshot.status) {
            self.send_preset(preset, &snapshot);
        }
    }

    /// Sends a heating preset; with heads but none mounted the core heats only the bed, which the notice says.
    pub fn send_preset(&self, preset: Command, snapshot: &Snapshot) {
        self.service.send(preset);
        if no_head_selected(&snapshot.tree) {
            self.show_notice("No head selected, nozzle not heated", false);
        }
    }

    /// Why `name` cannot be saved as a bed mesh profile, or that it replaces one; empty while nothing is typed.
    pub fn bed_mesh_name_hint(&self, name: &str) -> String {
        let name = name.trim();
        match mesh_name_problem(name) {
            Some(problem) => mesh_name_problem_text(problem).to_owned(),
            None if self.has_bed_mesh_profile(name) => "Overwrites this profile".to_owned(),
            None => String::new(),
        }
    }

    /// Why `name` cannot be saved as a bed mesh profile; empty if it can. The name dialog stays open until then.
    pub fn bed_mesh_name_refusal(name: &str) -> &'static str {
        match mesh_name_problem(name.trim()) {
            Some(MeshNameProblem::Empty) => "Enter a name for the profile",
            Some(problem) => mesh_name_problem_text(problem),
            None => "",
        }
    }

    /// Saves the active mesh as `name`; the dialog refuses a name Klipper would not take
    /// ([`Self::bed_mesh_name_refusal`]).
    pub fn save_bed_mesh(&self, name: &str) {
        if mesh_name_problem(name).is_none() {
            self.service.send(Command::SaveBedMesh { profile: name.to_owned() });
        }
    }

    fn has_bed_mesh_profile(&self, name: &str) -> bool {
        let snapshot = self.snapshot();
        snapshot
            .status
            .calibration
            .bed_mesh
            .as_ref()
            .is_some_and(|mesh| mesh.profiles.iter().any(|profile| profile == name))
    }

    /// Klipper would refuse the typed position of `axis` (G-code coordinates); false while it is no number.
    pub fn move_target_outside(&self, axis: Axis, typed: &str) -> bool {
        let Ok(position) = typed.trim().parse::<f64>() else { return false };
        moves::outside_range(&self.cache.borrow().snapshot.status.motion, axis, position)
    }

    /// Klipper would refuse `typed` as the target of `heater`; a text that is no number is not judged.
    pub fn heater_target_outside(&self, heater: &str, typed: &str) -> bool {
        let Ok(target) = typed.trim().parse::<f64>() else { return false };
        self.cache.borrow().snapshot.status.heater(heater).is_some_and(|heater| !heater.accepts_target(target))
    }

    /// What was sent to pause at `layer`, in the words of the dialog's button.
    pub fn layer_pause_notice(&self, layer: u32) -> String {
        view::layer_pause_notice(layer, self.cache.borrow().snapshot.status.job.current_layer)
    }

    /// The height `layer` of the running print will have, for the layer pause dialog.
    pub fn height_at_layer_text(&self, layer: i32) -> String {
        let Ok(layer) = u32::try_from(layer) else { return String::new() };
        let cache = self.cache.borrow();
        let job = &cache.snapshot.status.job;
        view::height_at_layer(job, cache.files.catalog.metadata(&job.filename), layer)
    }

    /// The tools of the file at `path` that do not fit what they would print with, for the question before the start.
    pub fn start_tools(&self, path: &str) -> Vec<ToolMatchItem> {
        let snapshot = self.snapshot();
        let lanes = self.lanes(&snapshot);
        let cache = self.cache.borrow();
        let Some(metadata) = cache.files.catalog.metadata(path) else { return Vec::new() };
        let matches = filament_match::match_tools(metadata, &snapshot.status, &lanes, &snapshot.sources.klipper);
        compared_tool_items(&matches, &snapshot.status, &lanes, |found| found.verdict.differs())
    }

    pub fn request_files(&self) {
        self.service.query(Query::Files);
        self.service.query(Query::PrintHistory);
        self.service.query(Query::SpoolList);
    }

    /// Marks or unmarks a file of the list; marked files can be deleted, a single one can be prepared.
    pub fn toggle_file_mark(&self, path: &str) {
        self.cache.borrow_mut().files.toggle_mark(path);
        self.show_file_rows();
    }

    pub fn clear_file_marks(&self) {
        self.cache.borrow_mut().files.clear_marks();
        self.show_file_rows();
    }

    /// The marked files, which are no longer marked afterwards.
    pub fn take_marked_files(&self) -> Vec<String> {
        let marked = self.cache.borrow_mut().files.take_marked();
        self.show_file_rows();
        marked
    }

    fn show_files(&self, files: Vec<FileEntry>) {
        {
            let mut guard = self.cache.borrow_mut();
            let cache = &mut *guard;
            cache.files.forget_vanished_marks(&files);
            cache.prepared.follow_files(files.iter().map(|file| file.path.as_str()));
            for outdated in cache.files.catalog.set_entries(files, &cache.shown_filename) {
                cache.files.thumbnails.remove(&outdated);
            }
        }
        self.show_file_rows();
        self.refresh_job_matches();
        self.ask_for_missing_details();
    }

    fn ask_for_missing_details(&self) {
        let missing = {
            let files = &mut self.cache.borrow_mut().files;
            files.catalog.take_needing_details(|path| files.thumbnails.contains_key(path))
        };
        for filename in missing {
            self.service.query(Query::FileDetails { filename });
        }
    }

    fn show_file_rows(&self) {
        self.files.show_rows(&self.cache.borrow().files);
        let Some(window) = self.window.upgrade() else { return };
        self.files.show_marks(&window.global::<Printer>(), &self.cache.borrow().files);
    }

    fn store_history(&self, history: PrintHistory) {
        {
            let mut cache = self.cache.borrow_mut();
            cache.newest_job = history.newest.clone();
            cache.files.catalog.store_history(history);
        }
        self.show_file_rows();
        self.ask_for_missing_details();
        self.refresh_job_texts();
    }

    fn store_metadata(&self, metadata: FileMetadata) {
        let filename = metadata.filename.clone();
        let (is_job, is_compared) = {
            let mut cache = self.cache.borrow_mut();
            cache.files.catalog.store_metadata(metadata);
            let is_job = cache.shown_filename == filename;
            (is_job, is_job || cache.prepared.path() == Some(filename.as_str()))
        };
        self.files.update_row(&self.cache.borrow().files, &filename);
        self.reorder_print_picture();
        if is_job {
            self.refresh_job_texts();
        }
        if is_compared {
            self.refresh_job_matches();
        }
    }

    fn store_thumbnail(&self, filename: &str, thumbnail: &ThumbnailImage, is_own: bool) {
        let Some(image) = thumbnail::to_image(thumbnail) else {
            log::debug!("thumbnail of {filename} cannot be shown");
            return;
        };
        let is_prepared = {
            let mut cache = self.cache.borrow_mut();
            cache.files.thumbnails.insert(filename.to_owned(), FilePicture { image, is_own });
            cache.prepared.path() == Some(filename)
        };
        self.files.update_row(&self.cache.borrow().files, filename);
        self.show_job_thumbnail();
        if is_prepared {
            self.refresh_job_matches();
        }
    }

    fn show_job_thumbnail(&self) {
        let Some(window) = self.window.upgrade() else { return };
        let printer = window.global::<Printer>();
        let cache = self.cache.borrow();
        match cache.files.thumbnails.get(&cache.shown_filename) {
            Some(FilePicture { image, is_own }) => {
                printer.set_job_thumbnail(image.clone());
                printer.set_job_thumbnail_is_own(*is_own);
                printer.set_has_job_thumbnail(true);
            }
            None => printer.set_has_job_thumbnail(false),
        }
    }
}

/// Seconds since 1970, the time of a setup result.
fn unix_now() -> i64 {
    i64::try_from(clock::since_epoch().as_secs()).unwrap_or(i64::MAX)
}

/// The snapshot comes from another printer than the shown one; the empty address is the display before its first
/// snapshot.
fn is_other_printer(shown: &str, arrived: &str) -> bool {
    !shown.is_empty() && shown != arrived
}

/// Moonraker and Klipper are there.
fn is_ready(snapshot: &Snapshot) -> bool {
    snapshot.connection == ConnectionState::Connected && snapshot.status.klippy_state == KlippyState::Ready
}

/// The job the print page shows, see [`job_end::shown_job`].
fn shown_job(cache: &Cache) -> ShownJob {
    let status = &cache.snapshot.status;
    let previous = status.previous_job.as_deref();
    job_end::shown_job(&status.job, previous, cache.newest_job.as_ref(), cache.cleared_job.as_ref())
}

fn job_spool<'a>(cache: &'a Cache, job: &PrintJob) -> Option<&'a Spool> {
    job_end::job_spool(job, cache.newest_job.as_ref(), &cache.files.catalog, cache.single_lane_spool.as_ref())
}

/// What is known about a paused or failed job and not in the status bar; empty if the bar says it all. A job Klipper
/// lost is not in the bar, which shows the restarted Klipper. `notice` holds the lines of a hidden Happy Hare dialog.
fn interruption_rest(status: &PrinterStatus, shown: &ShownJob, notice: &[String]) -> String {
    if let Some(loss) = shown.loss {
        return view::job_loss_text(loss);
    }
    // The bar does not know the notice: its line comes from the facts without it.
    let headline = pause::interruption(status).as_ref().map_or_default(view::interruption_headline);
    pause::interruption_with_notice(status, notice)
        .map_or_default(|interruption| view::interruption_rest(&interruption, &headline))
}

#[cfg(test)]
mod tests {
    use super::is_other_printer;

    #[test]
    fn only_a_change_of_address_is_another_printer() {
        assert!(is_other_printer("http://voron:7125", "http://sidewinder:7125"));
        assert!(!is_other_printer("http://voron:7125", "http://voron:7125"));
        assert!(!is_other_printer("", "http://voron:7125"));
    }
}
