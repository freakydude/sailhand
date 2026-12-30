//! Actions › Setup: the helper list, the steps of the open helper with their last results, and the values shown
//! beside the config. The core decides what exists and what is locked (`domain::setup`); this formats it.

use crate::calibration_view::screw_item;
use crate::format;
use crate::history_view::label;
use crate::items::replace_rows;
use crate::macro_view::run_item;
use crate::setup_detail;
use crate::setup_measure::{MeasureView, SPEED_KEY, measurement_id, rotation_text};
use crate::{
    AppWindow, MacroRun as MacroRunItem, Printer, ScrewItem, SetupActionItem, SetupHelperItem, SetupInputItem,
    SetupNav, SetupStepItem, SetupValueItem,
};
use chrono::{DateTime, Local, TimeZone};
use sailhand_core::Command;
use sailhand_core::domain::macro_runs::MacroRun;
use sailhand_core::domain::pid_tuning::PidTuning;
use sailhand_core::domain::setup::changer::{
    BEFORE_VALUE, BOWDEN_VALUE, ENCODER_VALUE, HUB_BOWDEN_VALUE, HubReset, LANE_VALUE, TD1_VALUE, back_to_hub,
};
use sailhand_core::domain::setup::endstop_phase::RANGE_SUFFIX;
use sailhand_core::domain::setup::hardware::PROBE_VALUE;
use sailhand_core::domain::setup::probe::{
    AVERAGE_VALUE, DEVIATION_VALUE, MAXIMUM_VALUE, MEDIAN_VALUE, MINIMUM_VALUE, NOZZLE_X_VALUE, NOZZLE_Y_VALUE,
    PROBE_X_VALUE, PROBE_Y_VALUE, RANGE_VALUE, SAMPLES_VALUE, X_OFFSET_VALUE, Y_OFFSET_VALUE, xy_offset,
};
use sailhand_core::domain::setup::resonance::{MAX_ACCEL_VALUE, SHAPER_FREQ_VALUE, SHAPER_TYPE_VALUE};
use sailhand_core::domain::setup::rotation::{Gear, ROTATION_DISTANCE_VALUE, gears};
use sailhand_core::domain::setup::stored_screws;
use sailhand_core::domain::setup::{
    Availability, Group, Helper, HelperId, InputId, InputKey, PendingStep, Prerequisite, ResultKey, SetupResults, Step,
    StepDetail, StepId, StepInputs, StepResult, TAP_Z_OFFSET, catalog, find_action, is_unnoticed,
    mesh_profile_not_loaded, offers_tap_offset, pending_steps, step_applies, step_detail, step_run, waiting_values,
};
use sailhand_core::domain::setup::{DELTA_RADIUS, DRIFT_MIN_TEMP, DRIVE_CURRENT, TABLE_RANGE, TAP_THRESHOLD};
use sailhand_core::sources::PrinterStatus;
use sailhand_core::sources::klipper::label as klipper_label;
use sailhand_core::sources::klipper::tuning::TuningKey;
use sailhand_core::sources::klipper::{Leveling, ScrewAdjustment, Setup, ZReference};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::fmt::Display;
use std::rc::Rc;

const LOCKED_TEXT: &str = "Locked while printing";
const PENDING_TEXT: &str = "pending";
const NAME_SEPARATOR: char = '/';
/// Name of the babystep in a step line (the value of `SET_GCODE_OFFSET Z`).
const BABYSTEP: &str = "babystep";
const TRIGGERED: &str = "TRIGGERED";
const NOT_CALIBRATED: &str = "Not calibrated";

/// What is chosen in the tab: helper, step and target by their keys; an empty helper is the list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Choice {
    helper: String,
    step: String,
    target: String,
}

#[derive(Default)]
pub struct SetupView {
    helpers: Rc<VecModel<SetupHelperItem>>,
    steps: Rc<VecModel<SetupStepItem>>,
    values: Rc<VecModel<SetupValueItem>>,
    targets: Rc<VecModel<SharedString>>,
    target_labels: Rc<VecModel<SharedString>>,
    screws: Rc<VecModel<ScrewItem>>,
    actions: Rc<VecModel<SetupActionItem>>,
    input_fields: Rc<VecModel<SetupInputItem>>,
    notes: Rc<VecModel<SharedString>>,
    answer: Rc<VecModel<SharedString>>,
    /// The macros the open step's scripts call: their newest run is the step's run.
    output_macros: RefCell<Vec<String>>,
    inputs: RefCell<StepInputs>,
    measure: MeasureView,
    /// The reset AFC offered after a calibration this display started failed.
    hub_reset: RefCell<Option<HubReset>>,
}

impl SetupView {
    pub fn bind(&self, printer: &Printer) {
        printer.set_setup_helpers(ModelRc::from(self.helpers.clone()));
        printer.set_setup_steps(ModelRc::from(self.steps.clone()));
        printer.set_setup_values(ModelRc::from(self.values.clone()));
        printer.set_setup_targets(ModelRc::from(self.targets.clone()));
        printer.set_setup_target_labels(ModelRc::from(self.target_labels.clone()));
        printer.set_setup_screws(ModelRc::from(self.screws.clone()));
        printer.set_setup_actions(ModelRc::from(self.actions.clone()));
        printer.set_setup_inputs(ModelRc::from(self.input_fields.clone()));
        printer.set_setup_notes(ModelRc::from(self.notes.clone()));
        printer.set_setup_answer(ModelRc::from(self.answer.clone()));
        self.measure.bind(printer);
    }

    /// Shows what this printer offers and corrects the choice where it points at something that is gone.
    pub fn show(&self, window: &AppWindow, setup: &Setup, status: &PrinterStatus, results: &SetupResults) {
        let helpers = catalog(setup, status);
        let nav = window.global::<SetupNav>();
        let chosen = chosen_in(window);
        let choice = corrected(setup, &helpers, chosen.clone());
        if choice != chosen {
            nav.set_helper(choice.helper.as_str().into());
            nav.set_step(choice.step.as_str().into());
            nav.set_target(choice.target.as_str().into());
        }
        let now = Local::now();
        replace_rows(&self.helpers, helper_items(&helpers, status, results, &now));
        let open = helpers.iter().find(|helper| helper.id.key() == choice.helper);
        let context = Context { setup, status, pending: pending_steps(setup, status), results, now: &now };
        let (steps, values, targets) = match open {
            Some(helper) => (
                step_items(helper, &choice.target, &context),
                value_items(helper, &choice, &context),
                helper.targets.clone(),
            ),
            None => Default::default(),
        };
        let detail = open.map_or_default(|helper| self.detail(helper, &choice, setup, status, results));
        // What the core worked out is the step's answer; the measured values behind it follow.
        let computed = detail.computed.iter().map(|(name, value)| computed_item(name, value, setup));
        let values: Vec<SetupValueItem> = computed.chain(values).map(shown_value).collect();
        replace_rows(&self.actions, detail.actions.iter().map(setup_detail::action_item).collect());
        replace_rows(&self.input_fields, self.measure.input_items(&detail));
        let notes = detail.notes.iter().map(|note| setup_detail::note_text(*note, &detail).into()).collect();
        replace_rows(&self.notes, notes);
        *self.output_macros.borrow_mut() = detail.script_macros();
        let (screws, measured) = screw_rows(&context);
        replace_rows(&self.screws, screws.iter().map(screw_item).collect());
        let printer = window.global::<Printer>();
        let gear = open.filter(|helper| helper.id == HelperId::RotationDistance).map(|_| choice.target.as_str());
        self.measure.open_gear(gear);
        self.measure.show(&printer, &detail);
        printer.set_setup_screws_measured(measured.into());
        printer.set_setup_has_config(values.iter().any(|value| !value.config.is_empty()));
        replace_rows(&self.steps, steps);
        replace_rows(&self.values, values);
        let labels = targets.iter().map(|target| target_label(open, setup, status, target).into()).collect();
        replace_rows(&self.targets, targets.into_iter().map(Into::into).collect());
        replace_rows(&self.target_labels, labels);
    }

    /// The macros whose newest run is the open step's run.
    pub fn output_macros(&self) -> Vec<String> {
        self.output_macros.borrow().clone()
    }

    /// The open step's newest run, like a macro's, with its first line as the command, and Klipper's answer where
    /// the step shows it ([`step_run`]).
    pub fn show_run(&self, printer: &Printer, run: Option<&MacroRun>) {
        let Some(run) = run else {
            printer.set_setup_run(MacroRunItem::default());
            replace_rows(&self.answer, Vec::new());
            return;
        };
        let shown = step_run(run);
        printer.set_setup_run(MacroRunItem { script: shown.command.into(), ..run_item(run) });
        replace_rows(&self.answer, shown.answer.into_iter().map(Into::into).collect());
    }

    /// Keeps a number entered at the open step; an unknown key or a step without helper is ignored. Returns the speed
    /// to measure with if that was chosen: it is a setting.
    pub fn set_input(&self, window: &AppWindow, key: &str, value: f64) -> Option<f64> {
        self.keep_input(&chosen_in(window), key, value)
    }

    fn keep_input(&self, choice: &Choice, key: &str, value: f64) -> Option<f64> {
        let mut inputs = self.inputs.borrow_mut();
        if key == SPEED_KEY {
            inputs.measure_speed = Some(value);
            return inputs.measure_speed;
        }
        if let Some(id) = measurement_id(key) {
            inputs.measurements.set_left(&choice.target, id, value);
        } else if let (Some(input), Some(helper), Some(step)) =
            (InputId::from_key(key), HelperId::from_key(&choice.helper), StepId::from_key(&choice.step))
        {
            let target = Some(choice.target.clone()).filter(|target| !target.is_empty());
            inputs.numbers.insert(InputKey { helper, step, target, input }, value);
        }
        None
    }

    /// The speed to measure with, as the settings keep it.
    pub fn set_measure_speed(&self, speed: Option<f64>) {
        self.inputs.borrow_mut().measure_speed = speed;
    }

    /// Deletes a measurement of the open gear.
    pub fn remove_measurement(&self, window: &AppWindow, id: i32) {
        if let Ok(id) = u32::try_from(id) {
            self.inputs.borrow_mut().measurements.remove(&chosen_in(window).target, id);
        }
    }

    /// A script has ended; whether that changes what the rotation distance helper shows.
    pub fn run_finished(&self, run: &MacroRun) -> bool {
        self.inputs.borrow_mut().rotation_run_ended(run)
    }

    /// A command was not carried out; whether that changes what the rotation distance helper shows.
    pub fn command_refused(&self, command: &Command) -> bool {
        self.inputs.borrow_mut().rotation_refused(command)
    }

    /// Klipper is not there, so nothing sent before is answered any more.
    pub fn cut_off(&self) {
        self.inputs.borrow_mut().rotation_cut_off();
    }

    /// Whether the open step shows this run of one of its [`SetupView::output_macros`].
    pub fn shows_run(&self, run: &MacroRun) -> bool {
        self.measure.shows_run(run)
    }

    /// A step has a new result: what was entered for the measurement before it no longer counts.
    pub fn result_arrived(&self, key: &ResultKey) {
        self.inputs.borrow_mut().result_arrived(key);
    }

    /// Another printer was chosen: what was entered and measured belongs to the previous one, even where the names
    /// match. The speed to measure with is a setting and stays.
    pub fn forget(&self) {
        let measure_speed = self.inputs.borrow().measure_speed;
        *self.inputs.borrow_mut() = StepInputs { measure_speed, ..StepInputs::default() };
        self.measure.forget();
        self.set_hub_reset(None);
    }

    /// The reset to offer at its lane, or that there is none (any more).
    pub fn set_hub_reset(&self, reset: Option<HubReset>) {
        *self.hub_reset.borrow_mut() = reset;
    }

    /// Whether the open helper shows what the filament changer saved, such as its gates' rotation distances.
    pub fn changer_values_in_view(window: &AppWindow) -> bool {
        let helper = window.global::<SetupNav>().get_helper();
        [HelperId::FilamentChanger, HelperId::RotationDistance].iter().any(|shown| helper == shown.key())
    }

    /// The command of the open step's action `key`, if the step has it and a print allows it now.
    pub fn action_command(
        &self,
        window: &AppWindow,
        setup: &Setup,
        status: &PrinterStatus,
        results: &SetupResults,
        key: &str,
    ) -> Option<Command> {
        self.command_for(chosen_in(window), setup, status, results, key)
    }

    /// The command is handed out to be sent: an extrusion is remembered for its row.
    fn command_for(
        &self,
        chosen: Choice,
        setup: &Setup,
        status: &PrinterStatus,
        results: &SetupResults,
        key: &str,
    ) -> Option<Command> {
        let helpers = catalog(setup, status);
        let choice = corrected(setup, &helpers, chosen);
        let helper = helpers.iter().find(|helper| helper.id.key() == choice.helper)?;
        let detail = self.detail(helper, &choice, setup, status, results);
        let action = find_action(&detail, key).filter(|action| action.availability == Availability::Ready)?;
        if helper.id == HelperId::RotationDistance {
            self.measure.sent(&action.command, &choice.target);
            self.inputs.borrow_mut().rotation_sent(action, &detail, &choice.target, status);
        }
        Some(action.command.clone())
    }

    fn detail(
        &self,
        helper: &Helper,
        choice: &Choice,
        setup: &Setup,
        status: &PrinterStatus,
        results: &SetupResults,
    ) -> StepDetail {
        let inputs = self.inputs.borrow();
        let mut detail = shown_steps(setup, helper, &choice.target)
            .find(|step| step.id.key() == choice.step)
            .map_or_default(|step| step_detail(setup, status, helper, step, &choice.target, &inputs, results));
        let reset = self.hub_reset.borrow();
        let reset =
            reset.as_ref().filter(|reset| helper.id == HelperId::FilamentChanger && reset.lane == choice.target);
        detail.actions.extend(reset.and_then(|reset| back_to_hub(reset, status)));
        detail
    }

    /// A jump from a message: `helper/step/target`, parts left empty where the message does not name them.
    pub fn open(&self, window: &AppWindow, name: &str) {
        let choice = choice_of_name(name);
        let nav = window.global::<SetupNav>();
        nav.set_helper(choice.helper.as_str().into());
        nav.set_step(choice.step.as_str().into());
        nav.set_target(choice.target.as_str().into());
    }

    /// The heater the Heaters helper shows, if it is open.
    pub fn heater_in_view(window: &AppWindow) -> Option<String> {
        let nav = window.global::<SetupNav>();
        let target = nav.get_target();
        (nav.get_helper() == HelperId::Heaters.key() && !target.is_empty()).then(|| target.into())
    }
}

/// The inputs the texts of one screen are made from.
struct Context<'a, Tz: TimeZone> {
    setup: &'a Setup,
    status: &'a PrinterStatus,
    /// What waits for `SAVE_CONFIG`, by step.
    pending: Vec<PendingStep>,
    results: &'a SetupResults,
    now: &'a DateTime<Tz>,
}

fn choice_of_name(name: &str) -> Choice {
    let mut parts = name.splitn(3, NAME_SEPARATOR).map(str::to_owned);
    Choice {
        helper: parts.next().unwrap_or_default(),
        step: parts.next().unwrap_or_default(),
        target: parts.next().unwrap_or_default(),
    }
}

fn chosen_in(window: &AppWindow) -> Choice {
    let nav = window.global::<SetupNav>();
    Choice { helper: nav.get_helper().into(), step: nav.get_step().into(), target: nav.get_target().into() }
}

/// The choice with what is gone left out: an unknown helper means the list, an unknown target the first one (none for
/// a helper without targets), a step that is not there for the target the first one that is.
fn corrected(setup: &Setup, helpers: &[Helper], mut choice: Choice) -> Choice {
    let Some(helper) = helpers.iter().find(|helper| helper.id.key() == choice.helper) else {
        return Choice::default();
    };
    if !helper.targets.contains(&choice.target) {
        choice.target = helper.targets.first().cloned().unwrap_or_default();
    }
    if !shown_steps(setup, helper, &choice.target).any(|step| step.id.key() == choice.step) {
        let first = shown_steps(setup, helper, &choice.target).next();
        choice.step = first.map_or_default(|step| step.id.key().to_owned());
    }
    choice
}

/// The steps of `helper` that are there for `target`.
fn shown_steps<'a>(setup: &'a Setup, helper: &'a Helper, target: &'a str) -> impl Iterator<Item = &'a Step> {
    helper.steps.iter().filter(move |step| step_applies(setup, step.id, target))
}

fn helper_items<Tz: TimeZone>(
    helpers: &[Helper],
    status: &PrinterStatus,
    results: &SetupResults,
    now: &DateTime<Tz>,
) -> Vec<SetupHelperItem>
where
    Tz::Offset: Display,
{
    helpers
        .iter()
        .map(|helper| SetupHelperItem {
            key: helper.id.key().into(),
            group: group_title(helper.group).into(),
            title: helper_title(helper.id).into(),
            state: helper_state(helper, status, results, now).into(),
            attention: helper.pending || (helper.id == HelperId::BedMesh && mesh_profile_not_loaded(status)),
        })
        .collect()
}

fn group_title(group: Group) -> &'static str {
    match group {
        Group::Hardware => "Hardware",
        Group::Probe => "Probe",
        Group::Bed => "Bed",
    }
}

fn target_label(helper: Option<&Helper>, setup: &Setup, status: &PrinterStatus, target: &str) -> String {
    match helper.map(|helper| helper.id) {
        Some(HelperId::LoadCell) => klipper_label(target),
        Some(HelperId::FilamentChanger) if status.happy_hare().is_some() => gate_label(target),
        // AFC's lanes as they are named in its config.
        Some(HelperId::FilamentChanger) => target.to_owned(),
        Some(HelperId::RotationDistance) => gear_label(setup, status, target),
        _ => label(status, target),
    }
}

fn gear_label(setup: &Setup, status: &PrinterStatus, target: &str) -> String {
    match gears(setup, status).into_iter().find(|(name, _)| name == target) {
        Some((_, Gear::Gate { .. })) => gate_label(target),
        Some((_, Gear::Lane(_))) => target.to_owned(),
        _ => label(status, target),
    }
}

fn gate_label(gate: &str) -> String {
    format!("Gate {gate}")
}

fn helper_title(helper: HelperId) -> &'static str {
    match helper {
        HelperId::Heaters => "Heaters",
        HelperId::ZHeight => "Z height",
        HelperId::EddyProbe => "Eddy probe",
        HelperId::Leveling => "Leveling",
        HelperId::BedMesh => "Bed mesh",
        HelperId::RotationDistance => "Rotation distance",
        HelperId::Resonances => "Resonances",
        HelperId::HardwareCheck => "Check",
        HelperId::Probe => "Probe",
        HelperId::LoadCell => "Load cell",
        HelperId::EndstopPhase => "Endstop phase",
        HelperId::FilamentChanger => "Filament changer",
    }
}

fn helper_state<Tz: TimeZone>(
    helper: &Helper,
    status: &PrinterStatus,
    results: &SetupResults,
    now: &DateTime<Tz>,
) -> String
where
    Tz::Offset: Display,
{
    match helper.id {
        HelperId::Heaters => counted(helper.targets.len() as f64, "heater"),
        HelperId::RotationDistance if results.latest_of(helper.id).is_none() => {
            counted(helper.targets.len() as f64, "gear")
        }
        HelperId::BedMesh => match status.calibration.bed_mesh.as_ref().map(|mesh| mesh.active.as_str()) {
            Some(active) if !active.is_empty() => active.to_owned(),
            _ if mesh_profile_not_loaded(status) => "Profile not loaded".to_owned(),
            _ => "No mesh loaded".to_owned(),
        },
        other => results.latest_of(other).map_or_default(|result| format::short_moment(now, result.at)),
    }
}

fn step_title(step: StepId, setup: &Setup) -> &'static str {
    match step {
        StepId::Home => "Home",
        StepId::PaperTest if setup.probe_beside_endstop() => "Paper test endstop",
        StepId::PaperTest => "Paper test",
        StepId::ProbePaperTest => "Paper test probe",
        StepId::FirstLayer => "First layer",
        StepId::ApplyOffset => "Apply offset",
        StepId::DriveCurrent => "Drive current",
        StepId::Position => "Position",
        StepId::ZHeights => "Z heights",
        StepId::TapThreshold => "Tap",
        StepId::Drift => "Drift",
        StepId::Level if setup.leveling == Some(Leveling::QuadGantry) => "Quad gantry level",
        StepId::Level => "Z tilt",
        StepId::MeasureScrews => "Measure screws",
        StepId::AdjustScrews => "Adjust screws",
        StepId::AxisTwist => "Axis twist",
        StepId::MeasureMesh | StepId::Measure => "Measure",
        StepId::MeshProfiles => "Profiles",
        StepId::Tune => "Tune",
        StepId::Heat => "Heat",
        StepId::Accelerometer => "Accelerometer",
        StepId::Shaper => "Input shaper",
        StepId::SaveConfig => "Save config",
        StepId::Endstops => "Endstops",
        StepId::Steppers => "Steppers",
        StepId::ProbeCheck => "Probe",
        StepId::ProbeAccuracy => "Accuracy",
        StepId::ProbeOffset => "X/Y offset",
        StepId::Diagnose => "Diagnose",
        StepId::Calibrate => "Calibrate",
        StepId::TestTap => "Test tap",
        StepId::BedTilt => "Bed tilt",
        StepId::DeltaCalibrate => "Delta calibrate",
        StepId::PhaseReport => "Phases",
        StepId::PhaseCalibrate => "Keep phase",
        StepId::EncoderResolution => "Encoder",
        StepId::OtherGates => "Other gates",
        StepId::LaneLength => "Lane to hub",
        StepId::BowdenLength => "Bowden",
        StepId::Td1Length => "TD-1",
    }
}

fn step_items<Tz: TimeZone>(helper: &Helper, target: &str, context: &Context<Tz>) -> Vec<SetupStepItem>
where
    Tz::Offset: Display,
{
    shown_steps(context.setup, helper, target)
        .enumerate()
        .map(|(index, step)| {
            if step.id == StepId::FirstLayer {
                return live_babystep_item(index, step, context);
            }
            let key = result_key(helper, step.id, target);
            let stored = context.results.get(&key);
            let unnoticed = is_unnoticed(&waiting_values(&context.pending, context.results, &key), stored);
            SetupStepItem {
                key: step.id.key().into(),
                number: i32::try_from(index + 1).unwrap_or(i32::MAX),
                title: step_title(step.id, context.setup).into(),
                result: match stored {
                    _ if unnoticed => PENDING_TEXT.to_owned(),
                    Some(result) => result_text(step.id, result),
                    None => String::new(),
                }
                .into(),
                time: stored
                    .filter(|_| !unnoticed)
                    .map_or_default(|result| format::short_moment(context.now, result.at))
                    .into(),
                available: step.availability == Availability::Ready,
                lock: lock_text(step).into(),
                hint: step.macro_hint.as_ref().map_or_default(|name| format!("Runs your macro {name}")).into(),
            }
        })
        .collect()
}

/// The first layer keeps no result: its line shows the babystep while there is one.
fn live_babystep_item<Tz: TimeZone>(index: usize, step: &Step, context: &Context<Tz>) -> SetupStepItem {
    let babystep = context.status.motion.homing_origin[2];
    SetupStepItem {
        key: step.id.key().into(),
        number: i32::try_from(index + 1).unwrap_or(i32::MAX),
        title: step_title(step.id, context.setup).into(),
        result: if babystep == 0.0 {
            String::new()
        } else {
            format!("{BABYSTEP} {}", format::typographic(&format!("{babystep:.3}")))
        }
        .into(),
        time: SharedString::new(),
        available: step.availability == Availability::Ready,
        lock: lock_text(step).into(),
        hint: step.macro_hint.as_ref().map_or_default(|name| format!("Runs your macro {name}")).into(),
    }
}

fn result_key(helper: &Helper, step: StepId, target: &str) -> ResultKey {
    let target = (!helper.targets.is_empty() && !target.is_empty()).then(|| target.to_owned());
    ResultKey { helper: helper.id, step, target }
}

fn lock_text(step: &Step) -> &'static str {
    match step.availability {
        Availability::Ready => "",
        Availability::Locked(_) => LOCKED_TEXT,
        Availability::Needs(Prerequisite::SavedDriveCurrent) => "Save the drive current first",
        Availability::Needs(Prerequisite::SavedZHeights) => "Save the Z heights first",
        Availability::Needs(Prerequisite::ZHeights) => "Measure and save the Z heights first",
        // The open step's buttons and notes show these.
        Availability::NeedsInput | Availability::Blocked => "",
    }
}

/// The short line of a step in the list.
fn result_text(step: StepId, result: &StepResult) -> String {
    let value = |name: &str| {
        result.values.iter().find(|(key, _)| key.eq_ignore_ascii_case(name)).map(|(_, value)| value.as_str())
    };
    match step {
        StepId::Tune => value("pid_kp").map_or_default(|kp| format!("Kp {kp}")),
        StepId::MeasureMesh => match (value("profile"), value("range")) {
            (Some(profile), Some(range)) => format!("{profile} · {range} mm"),
            _ => String::new(),
        },
        StepId::MeasureScrews => format!("{} screws", result.values.len()),
        // The span of the heights alone: the point count beside it does not fit the list.
        StepId::ZHeights => value(TABLE_RANGE).map_or_default(height_span),
        // The long option names do not fit the list: the step's title or one word stands for them.
        StepId::DriveCurrent => value(DRIVE_CURRENT).map_or_default(str::to_owned),
        StepId::TapThreshold => value(TAP_THRESHOLD).map_or_default(|threshold| format!("Threshold {threshold}")),
        StepId::Drift => value(DRIFT_MIN_TEMP)
            .and_then(|celsius| celsius.parse::<f64>().ok())
            .map_or_default(|celsius| format!("from {}", format::temperature(celsius, 1))),
        StepId::AxisTwist => twist_text(value("z_compensations"), "X")
            .or_else(|| twist_text(value("zy_compensations"), "Y"))
            .unwrap_or_default(),
        StepId::Level => "applied".to_owned(),
        StepId::Measure | StepId::OtherGates => value(ROTATION_DISTANCE_VALUE).map_or_default(rotation),
        StepId::Shaper => ["x", "y"]
            .iter()
            .filter_map(|axis| {
                let shaper = value(&format!("{SHAPER_TYPE_VALUE}_{axis}"))?;
                Some(format!("{} {shaper}", axis.to_ascii_uppercase()))
            })
            .collect::<Vec<_>>()
            .join(" · "),
        StepId::EncoderResolution => value(ENCODER_VALUE).map_or_default(str::to_owned),
        StepId::LaneLength | StepId::BowdenLength | StepId::Td1Length => {
            let length = result.values.first().and_then(|(_, value)| number(Some(value)));
            length.map_or_default(format::path_distance)
        }
        StepId::Endstops => endstops_text(result),
        StepId::ProbeCheck => value(PROBE_VALUE).map_or_default(state_text),
        StepId::ProbeOffset => match xy_offset(result) {
            // The long names do not fit the list: X and Y stand for `x_offset` and `y_offset`, the table has them.
            Some(offsets) => offsets
                .iter()
                .zip(["X", "Y"])
                .map(|((_, value), axis)| format!("{axis} {value}"))
                .collect::<Vec<_>>()
                .join(" · "),
            None if value(PROBE_X_VALUE).is_some() => "Probe read".to_owned(),
            None => String::new(),
        },
        // The span of the samples alone: the table has the rest.
        StepId::ProbeAccuracy => number(value(RANGE_VALUE)).map_or_default(format::probe_height),
        StepId::PhaseReport => match result.values.iter().filter(|(name, _)| !name.ends_with(RANGE_SUFFIX)).count() {
            0 => "No phases yet".to_owned(),
            steppers => counted(steppers as f64, "stepper"),
        },
        StepId::Calibrate => "Calibrated".to_owned(),
        StepId::BedTilt => "Tilt measured".to_owned(),
        StepId::DeltaCalibrate => number(value(DELTA_RADIUS))
            .map_or_else(|| "Measured".to_owned(), |radius| format!("delta_radius {}", format::axis_position(radius))),
        StepId::PhaseCalibrate => result
            .values
            .iter()
            .map(|(stepper, phase)| format!("{} {phase}", klipper_label(stepper)))
            .collect::<Vec<_>>()
            .join(" · "),
        _ => result.values.first().map_or_default(|(name, value)| format!("{name} {}", format::typographic(value))),
    }
}

/// `1 tap`, `3 taps`.
fn counted(count: f64, noun: &str) -> String {
    if count == 1.0 { format!("1 {noun}") } else { format!("{count:.0} {noun}s") }
}

/// An endstop's or the probe's state as Klipper answers it (`open`, `TRIGGERED`).
fn state_text(state: &str) -> String {
    if state.eq_ignore_ascii_case(TRIGGERED) { "Triggered".to_owned() } else { "Open".to_owned() }
}

/// `All open`, or the triggered endstops by name.
fn endstops_text(result: &StepResult) -> String {
    let triggered: Vec<String> = result
        .values
        .iter()
        .filter(|(_, state)| state.eq_ignore_ascii_case(TRIGGERED))
        .map(|(name, _)| klipper_label(name))
        .collect();
    if result.values.is_empty() {
        String::new()
    } else if triggered.is_empty() {
        "All open".to_owned()
    } else {
        format!("Triggered: {}", triggered.join(", "))
    }
}

fn number(text: Option<&str>) -> Option<f64> {
    text?.parse().ok()
}

/// A rotation distance with as many decimals as the core works them out.
fn rotation(text: &str) -> String {
    number(Some(text)).map_or_else(|| text.to_owned(), rotation_text)
}

/// The lowest and highest height of an Eddy table as the core keeps them, `0.500-4.000`.
fn height_span(range: &str) -> String {
    let heights = range.split_once('-').and_then(|(low, high)| Some((low.parse().ok()?, high.parse().ok()?)));
    heights.map_or_else(|| range.to_owned(), |(low, high)| format::height_span(low, high))
}

/// A value the core worked out for the open step, with the configured one beside it where there is one.
fn computed_item(name: &str, value: &str, setup: &Setup) -> SetupValueItem {
    let parsed = number(Some(value));
    let (shown_name, shown) = match name {
        BOWDEN_VALUE | LANE_VALUE | HUB_BOWDEN_VALUE | TD1_VALUE => ("Length", parsed.map(format::path_distance)),
        BEFORE_VALUE => ("Before", parsed.map(format::path_distance)),
        ENCODER_VALUE => ("Resolution", None),
        MAX_ACCEL_VALUE => (name, parsed.map(format::acceleration)),
        // The probe's offsets go into the config as Klipper writes them: name and number as they are.
        X_OFFSET_VALUE | Y_OFFSET_VALUE => (name, None),
        _ if name.starts_with(SHAPER_FREQ_VALUE) => (name, parsed.map(format::frequency)),
        _ => (name, None),
    };
    let config = match name {
        MAX_ACCEL_VALUE => setup.tuning.get(TuningKey::MaxAccel, "").map(format::acceleration),
        X_OFFSET_VALUE => setup.probe_xy_offset.map(|[x, _]| format!("{x:.3}")),
        Y_OFFSET_VALUE => setup.probe_xy_offset.map(|[_, y]| format!("{y:.3}")),
        _ => None,
    };
    SetupValueItem {
        name: shown_name.into(),
        result: match shown {
            Some(shown) => shown,
            // Only the changer's values may be missing.
            None if value.is_empty() => NOT_CALIBRATED.to_owned(),
            None if name == ROTATION_DISTANCE_VALUE => rotation(value),
            None => value.to_owned(),
        }
        .into(),
        active: SharedString::new(),
        config: config.unwrap_or_default().into(),
    }
}

/// `X · 3 points` from the list of compensations of an axis.
fn twist_text(compensations: Option<&str>, axis: &str) -> Option<String> {
    compensations.map(|list| format!("{axis} · {} points", list.split(',').count()))
}

/// The screws to list: Klipper's while it has them, else the stored ones with the time they were measured.
fn screw_rows<Tz: TimeZone>(context: &Context<Tz>) -> (Vec<ScrewAdjustment>, String)
where
    Tz::Offset: Display,
{
    let live = &context.status.calibration.screws;
    if !live.is_empty() {
        return (live.clone(), String::new());
    }
    let key = ResultKey { helper: HelperId::Leveling, step: StepId::MeasureScrews, target: None };
    let Some(result) = context.results.get(&key) else { return (Vec::new(), String::new()) };
    let screws = stored_screws(result);
    let measured = if screws.is_empty() {
        String::new()
    } else {
        format!("Measured {}", format::short_moment(context.now, result.at))
    };
    (screws, measured)
}

/// The configured value a Z height result stands beside.
fn config_value(setup: &Setup, status: &PrinterStatus, name: &str) -> String {
    let value = match name {
        "z_offset" => setup.probe_z_offset,
        "position_endstop" => setup.z_position_endstop,
        TAP_Z_OFFSET => status.calibration.eddy.as_ref().and_then(|eddy| eddy.tap_z_offset),
        _ => None,
    };
    value.map_or_default(|value| format!("{value:.3}"))
}

/// The configured value a step of Z height compares with before it has a result; none for an Eddy table, which no
/// single value describes.
fn z_config_name(setup: &Setup, status: &PrinterStatus, step: StepId) -> Option<&'static str> {
    match setup.z_reference()? {
        _ if step == StepId::ProbePaperTest => Some("z_offset"),
        ZReference::Probe => Some("z_offset"),
        ZReference::Endstop => Some("position_endstop"),
        ZReference::Eddy => (step == StepId::ApplyOffset && offers_tap_offset(setup, status)).then_some(TAP_Z_OFFSET),
    }
}

/// A row of the table with its numbers as they are shown everywhere: Klipper's hyphens become signs and dashes.
fn shown_value(item: SetupValueItem) -> SetupValueItem {
    let shown = |text: &str| format::typographic(text).into();
    SetupValueItem { result: shown(&item.result), config: shown(&item.config), ..item }
}

/// The Result | Config table of the chosen step.
fn value_items<Tz: TimeZone>(helper: &Helper, choice: &Choice, context: &Context<Tz>) -> Vec<SetupValueItem>
where
    Tz::Offset: Display,
{
    let Some(step) = helper.steps.iter().find(|step| step.id.key() == choice.step) else { return Vec::new() };
    let item = |name: &str, result: &str, config: &str| SetupValueItem {
        name: name.into(),
        result: result.into(),
        active: SharedString::new(),
        config: config.into(),
    };
    if step.id == StepId::Tune {
        return tune_items(helper, &choice.target, context);
    }
    if matches!(
        step.id,
        StepId::Endstops | StepId::ProbeCheck | StepId::ProbeOffset | StepId::ProbeAccuracy | StepId::PhaseReport
    ) {
        return result_rows(step.id, helper, choice, context);
    }
    if !matches!(
        step.id,
        StepId::PaperTest
            | StepId::ProbePaperTest
            | StepId::ApplyOffset
            | StepId::DriveCurrent
            | StepId::ZHeights
            | StepId::TapThreshold
            | StepId::Drift
            | StepId::MeasureMesh
            | StepId::AxisTwist
            | StepId::BedTilt
            | StepId::DeltaCalibrate
            | StepId::Calibrate
            | StepId::PhaseCalibrate
    ) {
        return Vec::new();
    }
    if still_calibrating(step.id, context.status) {
        return Vec::new();
    }
    let key = result_key(helper, step.id, &choice.target);
    let mut values = waiting_values(&context.pending, context.results, &key);
    if values.is_empty() {
        let stored = context.results.get(&key);
        values = stored.map_or_default(|result| result.values.clone());
    }
    if values.is_empty() && matches!(step.id, StepId::PaperTest | StepId::ProbePaperTest | StepId::ApplyOffset) {
        // Nothing found yet: the configured value stands alone.
        let name = z_config_name(context.setup, context.status, step.id);
        if let Some(name) = name.filter(|name| !config_value(context.setup, context.status, name).is_empty()) {
            values.push((name.to_owned(), String::new()));
        }
    }
    let config = |name: &str| config_value(context.setup, context.status, name);
    let shown_name = |name: &str| if step.id == StepId::PhaseCalibrate { klipper_label(name) } else { name.to_owned() };
    values.iter().map(|(name, value)| item(&shown_name(name), value, &config(name))).collect()
}

/// Whether Klipper waits in this step's calibration: values shown now would be those of the one before.
fn still_calibrating(step: StepId, status: &PrinterStatus) -> bool {
    match step {
        StepId::Calibrate => status.calibration.load_cell_calibrating,
        StepId::Drift => status.calibration.drift_running,
        _ => false,
    }
}

/// The rows of the steps of the hardware check, probe, load cell and endstop phase: what the last run found, by
/// readable name. The values the core works out for the open step (`x_offset`) come with its detail.
fn result_rows<Tz: TimeZone>(
    step: StepId,
    helper: &Helper,
    choice: &Choice,
    context: &Context<Tz>,
) -> Vec<SetupValueItem>
where
    Tz::Offset: Display,
{
    let Some(stored) = context.results.get(&result_key(helper, step, &choice.target)) else { return Vec::new() };
    let row = |name: String, result: String, config: String| SetupValueItem {
        name: name.into(),
        result: result.into(),
        active: SharedString::new(),
        config: config.into(),
    };
    stored
        .values
        .iter()
        .filter_map(|(name, value)| {
            let parsed = number(Some(value));
            let measured = |shown: Option<String>| shown.unwrap_or_else(|| value.clone());
            let (shown_name, shown, config) = match step {
                StepId::Endstops => (klipper_label(name), state_text(value), String::new()),
                StepId::ProbeCheck => ("Probe".to_owned(), state_text(value), String::new()),
                StepId::ProbeOffset => {
                    (position_name(name)?, measured(parsed.map(format::axis_position)), String::new())
                }
                StepId::ProbeAccuracy => (accuracy_name(name)?, accuracy_value(name, value), String::new()),
                StepId::PhaseReport => phase_row(name, value, stored)?,
                _ => return None,
            };
            Some(row(shown_name, shown, config))
        })
        .collect()
}

fn position_name(name: &str) -> Option<String> {
    match name {
        PROBE_X_VALUE => Some("Probe X".to_owned()),
        PROBE_Y_VALUE => Some("Probe Y".to_owned()),
        NOZZLE_X_VALUE => Some("Nozzle X".to_owned()),
        NOZZLE_Y_VALUE => Some("Nozzle Y".to_owned()),
        _ => None,
    }
}

fn accuracy_name(name: &str) -> Option<String> {
    let label = match name {
        SAMPLES_VALUE => "Samples",
        MAXIMUM_VALUE => "Maximum",
        MINIMUM_VALUE => "Minimum",
        RANGE_VALUE => "Range",
        AVERAGE_VALUE => "Average",
        MEDIAN_VALUE => "Median",
        DEVIATION_VALUE => "Standard deviation",
        _ => return None,
    };
    Some(label.to_owned())
}

/// The sample count as it is; every other statistic is a height in mm.
fn accuracy_value(name: &str, value: &str) -> String {
    match (name, number(Some(value))) {
        (SAMPLES_VALUE, _) | (_, None) => value.to_owned(),
        (_, Some(height)) => format::probe_height(height),
    }
}

/// One row per stepper: its phase and, in brackets, its range as Klipper reports them.
fn phase_row(name: &str, value: &str, report: &StepResult) -> Option<(String, String, String)> {
    if name.ends_with(RANGE_SUFFIX) {
        return None;
    }
    let range = report
        .values
        .iter()
        .find(|(key, _)| key.strip_suffix(RANGE_SUFFIX) == Some(name))
        .map_or_else(|| value.to_owned(), |(_, range)| format!("{value} ({range})"));
    Some((klipper_label(name), range, String::new()))
}

/// Kp, Ki and Kd: what `PID_CALIBRATE` found (waiting for `SAVE_CONFIG`, else the last one kept) beside printer.cfg.
fn tune_items<Tz: TimeZone>(helper: &Helper, target: &str, context: &Context<Tz>) -> Vec<SetupValueItem>
where
    Tz::Offset: Display,
{
    let tuning = PidTuning::of(context.status, target);
    let current = tuning.as_ref().and_then(|tuning| tuning.current);
    let stored = context.results.get(&result_key(helper, StepId::Tune, target));
    let kept = |name: &str| {
        stored
            .and_then(|result| result.values.iter().find(|(key, _)| key.eq_ignore_ascii_case(name)))
            .map_or_default(|(_, value)| value.clone())
    };
    let pending = tuning.and_then(|tuning| tuning.pending);
    let row = |name: &str, key: &str, found: Option<f64>, config: Option<f64>| SetupValueItem {
        name: name.into(),
        result: found.map_or_else(|| kept(key), |value| format!("{value:.3}")).into(),
        active: SharedString::new(),
        config: config.map_or_default(|value| format!("{value:.3}")).into(),
    };
    vec![
        row("Kp", "pid_kp", pending.map(|values| values.kp), current.map(|values| values.kp)),
        row("Ki", "pid_ki", pending.map(|values| values.ki), current.map(|values| values.ki)),
        row("Kd", "pid_kd", pending.map(|values| values.kd), current.map(|values| values.kd)),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{FixedOffset, Utc};
    use sailhand_core::domain::macro_runs::MacroRuns;
    use sailhand_core::sources::happy_hare::{MmuStatus, UnitCalibration};
    use sailhand_core::sources::klipper::{
        CalibrationSetup, ExtruderConfig, Heater, KlippyState, LaneDrive, PendingSection, PidValues, ProbeKind,
        TwistAxis,
    };
    use sailhand_core::sources::moonraker_server::gcode_store::{ConsoleKind, ConsoleLine};

    fn now() -> DateTime<FixedOffset> {
        FixedOffset::east_opt(0).unwrap().with_ymd_and_hms(2026, 12, 7, 14, 0, 0).unwrap()
    }

    fn at(hour: u32, day: u32) -> i64 {
        Utc.with_ymd_and_hms(2026, 12, day, hour, 43, 0).unwrap().timestamp()
    }

    fn result(at: i64, values: &[(&str, &str)]) -> StepResult {
        StepResult {
            at,
            section: None,
            values: values.iter().map(|(name, value)| ((*name).to_owned(), (*value).to_owned())).collect(),
        }
    }

    fn heater(object: &str, pid: Option<PidValues>) -> Heater {
        Heater { object: object.into(), pid, ..Heater::default() }
    }

    fn heater_status(pending: Vec<PendingSection>) -> PrinterStatus {
        let current = PidValues { kp: 21.527, ki: 1.063, kd: 108.982 };
        let mut status = PrinterStatus { heaters: vec![heater("extruder", Some(current))], ..PrinterStatus::default() };
        status.calibration.pending = pending;
        status
    }

    fn pending_pid(kp: &str) -> PendingSection {
        let options = [("pid_Kp", kp), ("pid_Ki", "1.152"), ("pid_Kd", "115.840")];
        PendingSection {
            section: "extruder".into(),
            options: Some(options.iter().map(|(name, value)| ((*name).to_owned(), (*value).to_owned())).collect()),
        }
    }

    fn z_height_setup() -> Setup {
        Setup { probe: true, ..Setup::default() }
    }

    fn the_helper(setup: &Setup, status: &PrinterStatus, id: HelperId) -> Helper {
        catalog(setup, status).into_iter().find(|helper| helper.id == id).unwrap()
    }

    #[test]
    fn worked_out_values_have_units_and_the_configured_value_beside() {
        let extruder =
            ExtruderConfig { name: "extruder".into(), rotation_distance: 22.6789, max_extrude_only_mm: 50.0 };
        let setup = Setup { extruders: vec![extruder], probe_xy_offset: Some([1.5, 2.0]), ..Setup::default() };
        let offset = computed_item(X_OFFSET_VALUE, "1.6", &setup);
        assert_eq!((offset.name.as_str(), offset.config.as_str()), ("x_offset", "1.500"));
        let rotation = computed_item(ROTATION_DISTANCE_VALUE, "21.9994", &setup);
        assert_eq!((rotation.result.as_str(), rotation.config.as_str()), ("21.999", ""));
        let frequency = computed_item("shaper_freq_x", "53.8", &setup);
        assert_eq!(frequency.result, format::frequency(53.8));
    }

    #[test]
    fn the_hardware_probe_and_phase_steps_say_what_they_found_in_one_line() {
        let line = |step, values: &[(&str, &str)]| result_text(step, &result(at(12, 7), values));
        assert_eq!(line(StepId::Endstops, &[("stepper_x", "open"), ("stepper_z", "open")]), "All open");
        assert_eq!(
            line(StepId::Endstops, &[("stepper_x", "open"), ("stepper_z", "TRIGGERED")]),
            "Triggered: Stepper Z"
        );
        assert_eq!(line(StepId::ProbeCheck, &[("probe", "TRIGGERED")]), "Triggered");
        assert_eq!(line(StepId::PhaseReport, &[]), "No phases yet");
        let phases = [("stepper_z", "7/64"), ("stepper_z range", "6-8")];
        assert_eq!(line(StepId::PhaseReport, &phases), "1 stepper");
        assert_eq!(
            line(StepId::PhaseCalibrate, &[("stepper_z", "7/64"), ("stepper_z1", "12/64")]),
            "Stepper Z 7/64 · Stepper Z1 12/64"
        );
    }

    #[test]
    fn the_phase_rows_put_each_steppers_range_beside_its_phase() {
        let calibration = CalibrationSetup { endstop_phase: true, ..CalibrationSetup::default() };
        let setup = Setup { probe: true, probe_kind: Some(ProbeKind::Probe), calibration, ..Setup::default() };
        let status = PrinterStatus::default();
        let mut results = SetupResults::default();
        let key = |helper, step| ResultKey { helper, step, target: None };
        let phases = [("stepper_z", "7/64"), ("stepper_z range", "6-8")];
        results.0.insert(key(HelperId::EndstopPhase, StepId::PhaseReport), result(at(12, 7), &phases));
        let context = Context {
            setup: &setup,
            status: &status,
            pending: pending_steps(&setup, &status),
            results: &results,
            now: &now(),
        };
        let rows = |helper_id, step: &str| {
            let helper = the_helper(&setup, &status, helper_id);
            let choice = Choice { helper: helper_id.key().into(), step: step.into(), target: String::new() };
            value_items(&helper, &choice, &context)
                .iter()
                .map(|row| (row.name.to_string(), row.result.to_string()))
                .collect::<Vec<_>>()
        };
        assert_eq!(rows(HelperId::EndstopPhase, "phase_report"), [("Stepper Z".into(), "7/64 (6-8)".into())]);
    }

    #[test]
    fn steps_show_the_last_result_and_its_time() {
        let setup = z_height_setup();
        let status = PrinterStatus::default();
        let mut results = SetupResults::default();
        let key = ResultKey { helper: HelperId::ZHeight, step: StepId::PaperTest, target: None };
        results.0.insert(key.clone(), result(at(12, 7), &[("z_offset", "0.550")]));
        let helper = the_helper(&setup, &status, HelperId::ZHeight);
        let context = Context {
            setup: &setup,
            status: &status,
            pending: pending_steps(&setup, &status),
            results: &results,
            now: &now(),
        };

        let steps = step_items(&helper, "", &context);

        let paper = steps.iter().find(|step| step.key == "paper_test").unwrap();
        assert_eq!((paper.time.as_str(), paper.result.as_str()), ("12:43", "z_offset 0.550"));
        results.0.insert(key, result(at(12, 5), &[("z_offset", "0.550")]));
        let context = Context {
            setup: &setup,
            status: &status,
            pending: pending_steps(&setup, &status),
            results: &results,
            now: &now(),
        };
        let steps = step_items(&helper, "", &context);
        assert_eq!(steps.iter().find(|step| step.key == "paper_test").unwrap().time.as_str(), "05.12.");
        assert_eq!(steps[0].time.as_str(), "", "a step without a result shows no time");
    }

    #[test]
    fn pid_values_show_found_beside_config() {
        let status = heater_status(vec![pending_pid("23.104")]);
        let setup = Setup::default();
        let results = SetupResults::default();
        let context = Context {
            setup: &setup,
            status: &status,
            pending: pending_steps(&setup, &status),
            results: &results,
            now: &now(),
        };
        let helper = the_helper(&setup, &status, HelperId::Heaters);
        let choice = Choice { helper: "heaters".into(), step: "tune".into(), target: "extruder".into() };

        let values = value_items(&helper, &choice, &context);

        let row =
            |index: usize| (values[index].name.as_str(), values[index].result.as_str(), values[index].config.as_str());
        assert_eq!(row(0), ("Kp", "23.104", "21.527"));
        assert_eq!(row(2), ("Kd", "115.840", "108.982"));
        let steps = step_items(&helper, "extruder", &context);
        assert_eq!(steps[0].result.as_str(), PENDING_TEXT, "values waiting at connect show as pending");
    }

    #[test]
    fn values_that_came_unwatched_show_as_pending_over_an_older_result() {
        let status = heater_status(vec![pending_pid("23.104")]);
        let setup = Setup::default();
        let mut results = SetupResults::default();
        let key = ResultKey { helper: HelperId::Heaters, step: StepId::Tune, target: Some("extruder".into()) };
        results.0.insert(key.clone(), result(at(12, 5), &[("pid_Kp", "22.000")]));
        let helper = the_helper(&setup, &status, HelperId::Heaters);
        let context = Context {
            setup: &setup,
            status: &status,
            pending: pending_steps(&setup, &status),
            results: &results,
            now: &now(),
        };
        assert_eq!(step_items(&helper, "extruder", &context)[0].result.as_str(), PENDING_TEXT);
        let same = [("pid_Kp", "23.104"), ("pid_Ki", "1.152"), ("pid_Kd", "115.840")];
        results.0.insert(key, result(at(12, 5), &same));
        let context = Context {
            setup: &setup,
            status: &status,
            pending: pending_steps(&setup, &status),
            results: &results,
            now: &now(),
        };
        assert_eq!(step_items(&helper, "extruder", &context)[0].result.as_str(), "Kp 23.104");
    }

    #[test]
    fn the_paper_test_stands_beside_the_configured_offset() {
        let setup = Setup { probe: true, probe_z_offset: Some(1.0), ..Setup::default() };
        let mut status = PrinterStatus::default();
        let results = SetupResults::default();
        let helper = the_helper(&setup, &status, HelperId::ZHeight);
        let choice = Choice { helper: "z_height".into(), step: "paper_test".into(), target: String::new() };
        let row = |status: &PrinterStatus| {
            let context = Context {
                setup: &setup,
                status,
                pending: pending_steps(&setup, status),
                results: &results,
                now: &now(),
            };
            let values = value_items(&helper, &choice, &context);
            (values[0].result.to_string(), values[0].config.to_string())
        };
        assert_eq!(row(&status), (String::new(), "1.000".to_owned()));
        let options = Some(vec![("z_offset".to_owned(), "1.800".to_owned())]);
        status.calibration.pending = vec![PendingSection { section: "probe".into(), options }];
        assert_eq!(row(&status), ("1.800".to_owned(), "1.000".to_owned()));
    }

    #[test]
    fn an_eddy_babystep_goes_to_the_table_or_to_tap_z_offset_beside_its_config() {
        use sailhand_core::sources::klipper::EddyProbe;
        let setup = Setup { probe: true, eddy_probe: Some("eddy".into()), ..Setup::default() };
        let mut eddy = EddyProbe { name: "eddy".into(), tap_z_offset: Some(0.0), ..EddyProbe::default() };
        eddy.tap_threshold.current = Some("0.582".into());
        let mut status = PrinterStatus::default();
        status.calibration.eddy = Some(eddy);
        let results = SetupResults::default();
        let helper = the_helper(&setup, &status, HelperId::ZHeight);
        let choice = Choice { helper: "z_height".into(), step: "apply_offset".into(), target: String::new() };
        let rows = |status: &PrinterStatus| {
            let context = Context {
                setup: &setup,
                status,
                pending: pending_steps(&setup, status),
                results: &results,
                now: &now(),
            };
            let values = value_items(&helper, &choice, &context);
            values.iter().map(|value| format!("{} {} {}", value.name, value.result, value.config)).collect::<Vec<_>>()
        };
        assert_eq!(rows(&status), ["tap_z_offset  0.000"], "the configured value before anything is applied");
        status.calibration.eddy.as_mut().unwrap().table_shift = Some(-0.05);
        let options = Some(vec![("tap_z_offset".to_owned(), "0.050".to_owned())]);
        status.calibration.pending = vec![PendingSection { section: "probe_eddy_current eddy".into(), options }];
        assert_eq!(rows(&status), ["babystep -0.050 ", "tap_z_offset 0.050 0.000"]);
    }

    #[test]
    fn a_value_the_paper_test_found_is_not_pending_at_applying() {
        let setup = z_height_setup();
        let mut status = PrinterStatus::default();
        let options = Some(vec![("z_offset".to_owned(), "1.800".to_owned())]);
        status.calibration.pending = vec![PendingSection { section: "probe".into(), options }];
        let mut results = SetupResults::default();
        let paper = ResultKey { helper: HelperId::ZHeight, step: StepId::PaperTest, target: None };
        results.0.insert(paper, result(at(12, 7), &[("z_offset", "1.800")]));
        let helper = the_helper(&setup, &status, HelperId::ZHeight);
        let context = Context {
            setup: &setup,
            status: &status,
            pending: pending_steps(&setup, &status),
            results: &results,
            now: &now(),
        };
        let steps = step_items(&helper, "", &context);
        let line = |key: &str| steps.iter().find(|step| step.key == key).unwrap().result.to_string();
        assert_eq!((line("paper_test").as_str(), line("apply_offset").as_str()), ("z_offset 1.800", ""));
    }

    fn waiting(section: &str, options: &[(&str, &str)]) -> PendingSection {
        let options = options.iter().map(|(name, value)| ((*name).to_owned(), (*value).to_owned())).collect();
        PendingSection { section: section.into(), options: Some(options) }
    }

    /// The line of a step and the names of its values, with `pending` waiting and nothing noticed by Sailhand.
    fn unwatched(setup: &Setup, pending: PendingSection, id: HelperId, step: StepId) -> (String, Vec<String>) {
        let mut status = PrinterStatus::default();
        status.calibration.pending = vec![pending];
        let results = SetupResults::default();
        let context =
            Context { setup, status: &status, pending: pending_steps(setup, &status), results: &results, now: &now() };
        let helper = the_helper(setup, &status, id);
        assert!(helper.pending, "{id:?} has something to save");
        let target = helper.targets.first().cloned().unwrap_or_default();
        let line = step_items(&helper, &target, &context).into_iter().find(|item| item.key == step.key()).unwrap();
        let choice = Choice { helper: id.key().into(), step: step.key().into(), target };
        let names = value_items(&helper, &choice, &context).iter().map(|value| value.name.to_string()).collect();
        (line.result.to_string(), names)
    }

    #[test]
    fn a_calibration_made_elsewhere_shows_at_its_step() {
        let calibration = CalibrationSetup {
            bed_mesh: true,
            bed_tilt: true,
            delta_calibrate: true,
            endstop_phase: true,
            axis_twist: vec![TwistAxis::X],
            ..CalibrationSetup::default()
        };
        let setup = Setup {
            probe: true,
            eddy_probe: Some("btt".into()),
            eddy_drift: true,
            known_commands: ["TEMPERATURE_PROBE_CALIBRATE".to_owned()].into(),
            load_cells: vec!["load_cell".into()],
            resonance_tester: true,
            calibration,
            ..Setup::default()
        };
        let cell = [("counts_per_gram", "73.0"), ("reference_tare_counts", "-598")];
        let shaper = [("shaper_type_x", "mzv"), ("shaper_freq_x", "53.8")];
        let drift = [("drift_calibration", "1, 2, 3"), ("drift_calibration_min_temp", "31.5")];
        let cases: [(PendingSection, HelperId, StepId, &[&str]); 7] = [
            (
                waiting("load_cell", &cell),
                HelperId::LoadCell,
                StepId::Calibrate,
                &["counts_per_gram", "reference_tare_counts"],
            ),
            (
                waiting("axis_twist_compensation", &[("z_compensations", "0.01, 0")]),
                HelperId::BedMesh,
                StepId::AxisTwist,
                &["z_compensations"],
            ),
            (
                waiting("temperature_probe btt", &drift),
                HelperId::EddyProbe,
                StepId::Drift,
                &["drift_calibration_min_temp"],
            ),
            (waiting("bed_tilt", &[("x_adjust", "0.1")]), HelperId::Leveling, StepId::BedTilt, &["x_adjust"]),
            (
                waiting("printer", &[("delta_radius", "174.25")]),
                HelperId::Leveling,
                StepId::DeltaCalibrate,
                &["delta_radius"],
            ),
            (
                waiting("endstop_phase stepper_z", &[("trigger_phase", "7/64")]),
                HelperId::EndstopPhase,
                StepId::PhaseCalibrate,
                &["Stepper Z"],
            ),
            // Its values come with the step's detail, which the core works out.
            (waiting("input_shaper", &shaper), HelperId::Resonances, StepId::Shaper, &[]),
        ];
        for (pending, helper, step, names) in cases {
            let (line, shown) = unwatched(&setup, pending, helper, step);
            assert_eq!((line.as_str(), shown), (PENDING_TEXT, names.iter().map(|name| (*name).to_owned()).collect()));
        }
    }

    #[test]
    fn a_load_cells_calibration_is_no_value_of_the_paper_test() {
        let setup = Setup {
            probe: true,
            probe_kind: Some(ProbeKind::LoadCell),
            load_cells: vec!["load_cell_probe".into()],
            ..Setup::default()
        };
        let mut status = PrinterStatus::default();
        let options = [("counts_per_gram", "73.0"), ("reference_tare_counts", "-598")];
        status.calibration.pending = vec![waiting("load_cell_probe", &options)];
        let results = SetupResults::default();
        let context = Context {
            setup: &setup,
            status: &status,
            pending: pending_steps(&setup, &status),
            results: &results,
            now: &now(),
        };
        let helper = the_helper(&setup, &status, HelperId::ZHeight);
        for (index, step) in step_items(&helper, "", &context).iter().enumerate() {
            assert_eq!(step.result.as_str(), "", "step {index} {}", step.key);
        }
        let choice = Choice { helper: "z_height".into(), step: "paper_test".into(), target: String::new() };
        assert_eq!(value_items(&helper, &choice, &context).len(), 0);
    }

    #[test]
    fn a_calibration_that_still_waits_shows_no_values_of_the_one_before() {
        let setup = Setup { load_cells: vec!["load_cell".into()], ..Setup::default() };
        let mut results = SetupResults::default();
        let key = ResultKey { helper: HelperId::LoadCell, step: StepId::Calibrate, target: Some("load_cell".into()) };
        results.0.insert(key, result(at(12, 7), &[("counts_per_gram", "73.0")]));
        let mut status = PrinterStatus::default();
        let rows = |status: &PrinterStatus| {
            let pending = pending_steps(&setup, status);
            let context = Context { setup: &setup, status, pending, results: &results, now: &now() };
            let helper = the_helper(&setup, status, HelperId::LoadCell);
            let choice = Choice { helper: "load_cell".into(), step: "calibrate".into(), target: "load_cell".into() };
            value_items(&helper, &choice, &context).len()
        };
        assert_eq!(rows(&status), 1);
        status.calibration.load_cell_calibrating = true;
        assert_eq!(rows(&status), 0);
    }

    #[test]
    fn the_first_layer_line_shows_the_babystep_while_there_is_one() {
        let setup = z_height_setup();
        let mut status = PrinterStatus::default();
        let results = SetupResults::default();
        let helper = the_helper(&setup, &status, HelperId::ZHeight);
        let line = |status: &PrinterStatus| {
            let context = Context {
                setup: &setup,
                status,
                pending: pending_steps(&setup, status),
                results: &results,
                now: &now(),
            };
            step_items(&helper, "", &context).into_iter().find(|step| step.key == "first_layer").unwrap().result
        };
        assert_eq!(line(&status).as_str(), "");
        status.motion.homing_origin[2] = -0.05;
        assert_eq!(line(&status).as_str(), "babystep −0.050");
    }

    #[test]
    fn stored_screws_are_listed_with_their_time_once_klipper_has_none() {
        let setup = Setup::default();
        let status = PrinterStatus::default();
        let mut results = SetupResults::default();
        results.0.insert(
            ResultKey { helper: HelperId::Leveling, step: StepId::MeasureScrews, target: None },
            result(at(12, 7), &[("back left", "base"), ("front left", "CW 00:18")]),
        );
        let context = Context {
            setup: &setup,
            status: &status,
            pending: pending_steps(&setup, &status),
            results: &results,
            now: &now(),
        };

        let (screws, measured) = screw_rows(&context);

        assert_eq!((screws.len(), measured.as_str()), (2, "Measured 12:43"));
    }

    #[test]
    fn eddy_results_are_short_lines() {
        let heights = result(0, &[("points", "12"), ("range", "0.500-4.000")]);
        assert_eq!(result_text(StepId::ZHeights, &heights), "0.50–4.00 mm");
        let drift = result(0, &[("drift_calibration_min_temp", "31.5")]);
        assert_eq!(result_text(StepId::Drift, &drift), format!("from {}", format::temperature(31.5, 1)));
        let current = result(0, &[("reg_drive_current", "15")]);
        assert_eq!(result_text(StepId::DriveCurrent, &current), "15");
        let tap = result(0, &[("tap_threshold", "0.582")]);
        assert_eq!(result_text(StepId::TapThreshold, &tap), "Threshold 0.582");
    }

    #[test]
    fn a_vanished_target_falls_back_to_the_first() {
        let setup = Setup::default();
        let status = heater_status(Vec::new());
        let helpers = catalog(&setup, &status);
        let choice = Choice { helper: "heaters".into(), step: "gone".into(), target: "heater_generic chamber".into() };

        let corrected = corrected(&setup, &helpers, choice);

        assert_eq!(corrected, Choice { helper: "heaters".into(), step: "tune".into(), target: "extruder".into() });
        let unknown = Choice { helper: "bed_mesh".into(), ..Choice::default() };
        let list = super::corrected(&setup, &helpers, unknown);
        assert_eq!(list, Choice::default(), "a helper this printer lacks is the list");
    }

    #[test]
    fn a_jump_name_opens_helper_step_and_target() {
        assert_eq!(
            choice_of_name("heaters/tune/heater_generic chamber"),
            Choice { helper: "heaters".into(), step: "tune".into(), target: "heater_generic chamber".into() }
        );
        assert_eq!(
            choice_of_name("bed_mesh/measure_mesh/"),
            Choice { helper: "bed_mesh".into(), step: "measure_mesh".into(), target: String::new() }
        );
        assert_eq!(choice_of_name(""), Choice::default());
    }

    #[test]
    fn the_state_of_a_helper_is_its_count_profile_or_last_time() {
        let setup = Setup {
            probe: true,
            calibration: CalibrationSetup { bed_mesh: true, ..CalibrationSetup::default() },
            ..Setup::default()
        };
        let status = heater_status(Vec::new());
        let mut results = SetupResults::default();
        results.0.insert(
            ResultKey { helper: HelperId::ZHeight, step: StepId::PaperTest, target: None },
            result(at(12, 7), &[("z_offset", "0.550")]),
        );
        let helpers = catalog(&setup, &status);

        let items = helper_items(&helpers, &status, &results, &now());

        let state = |key: &str| items.iter().find(|item| item.key == key).unwrap().state.to_string();
        assert_eq!(state("heaters"), "1 heater");
        assert_eq!(state("bed_mesh"), "No mesh loaded");
        assert_eq!(state("z_height"), "12:43");
    }

    #[test]
    fn changer_values_have_units_and_say_when_they_are_missing() {
        let shown = |name: &str, value: &str| {
            let item = computed_item(name, value, &Setup::default());
            (item.name.to_string(), item.result.to_string())
        };
        assert_eq!(shown(BOWDEN_VALUE, "700.5"), ("Length".into(), format::path_distance(700.5)));
        assert_eq!(shown(BEFORE_VALUE, "80"), ("Before".into(), format::path_distance(80.0)));
        assert_eq!(shown(ENCODER_VALUE, "0.9000"), ("Resolution".into(), "0.9000".into()));
        assert_eq!(shown(LANE_VALUE, "").1, NOT_CALIBRATED);
        assert_eq!(shown(ROTATION_DISTANCE_VALUE, "").1, NOT_CALIBRATED);
    }

    #[test]
    fn changer_results_are_short_lines() {
        let line = |step, name: &str, value: &str| result_text(step, &result(0, &[(name, value), (BEFORE_VALUE, "1")]));
        assert_eq!(line(StepId::LaneLength, LANE_VALUE, "100"), format::path_distance(100.0));
        assert_eq!(line(StepId::Td1Length, TD1_VALUE, "900.5"), format::path_distance(900.5));
        assert_eq!(line(StepId::Measure, ROTATION_DISTANCE_VALUE, "22.1625"), rotation("22.1625"));
        assert_eq!(line(StepId::EncoderResolution, ENCODER_VALUE, "0.9000"), "0.9000");
    }

    /// Two extruders, a changer with two gates of their own gear and an AFC lane.
    fn gear_setup() -> Setup {
        let extruder =
            |name: &str| ExtruderConfig { name: name.into(), rotation_distance: 22.679, max_extrude_only_mm: 500.0 };
        let lane = LaneDrive { lane: "lane1".into(), section: "AFC_stepper lane1".into(), rotation_distance: 4.65 };
        Setup {
            extruders: vec![extruder("extruder"), extruder("extruder1")],
            lane_drives: vec![lane],
            known_commands: ["MMU_CALIBRATE_GEAR".to_owned()].into_iter().collect(),
            ..Setup::default()
        }
    }

    /// Hot, with gate 0 selected.
    fn gear_status() -> PrinterStatus {
        let unit = UnitCalibration {
            unit: "T".into(),
            num_gates: 2,
            gear: vec![Some(22.679), None],
            encoder: vec![None; 2],
            gear_per_gate: true,
            ..UnitCalibration::default()
        };
        let mmu = MmuStatus {
            version: "4.1.0".into(),
            enabled: true,
            gate: 0,
            calibration: vec![unit],
            ..MmuStatus::default()
        };
        let mut status = PrinterStatus { klippy_state: KlippyState::Ready, mmu: Some(mmu), ..PrinterStatus::default() };
        status.extruder.can_extrude = true;
        status.motion.extrude_factor = 1.0;
        status
    }

    fn measure_of(target: &str) -> Choice {
        Choice { helper: "rotation_distance".into(), step: "measure".into(), target: target.into() }
    }

    /// Presses Extrude at the gear and returns the run of its script, finished well.
    fn extruded(view: &SetupView, target: &str) -> MacroRun {
        let (setup, status) = (gear_setup(), gear_status());
        let results = SetupResults::default();
        let command = view.command_for(measure_of(target), &setup, &status, &results, "extrude");
        let Some(Command::SetupScript { script, .. }) = command else { panic!("no script: {command:?}") };
        let mut runs = MacroRuns::default();
        runs.start(1, &script, 0.0);
        let message = format!("// Extruder '{target}' rotation distance set to 22.679000");
        runs.add_line(&ConsoleLine { kind: ConsoleKind::Response, message, time: 1.0 });
        runs.finish(1, None, 2.0, Some(serde_json::json!({ "mmu": { "gate": 0 } })));
        runs.last(script.split_whitespace().next().unwrap()).unwrap().clone()
    }

    fn row_count(view: &SetupView, target: &str) -> usize {
        view.inputs.borrow().measurements.of(target).len()
    }

    fn rows_at_the_extruder_and_the_gate() -> SetupView {
        let view = SetupView::default();
        for target in ["extruder", "0"] {
            assert!(view.run_finished(&extruded(&view, target)), "{target}");
        }
        view
    }

    #[test]
    fn saving_or_setting_clears_the_rows_of_its_gear_only() {
        let view = rows_at_the_extruder_and_the_gate();
        let key = |target: &str| ResultKey {
            helper: HelperId::RotationDistance,
            step: StepId::Measure,
            target: Some(target.into()),
        };

        view.result_arrived(&key("0"));
        assert_eq!((row_count(&view, "extruder"), row_count(&view, "0")), (1, 0));
        view.result_arrived(&key("extruder"));
        assert_eq!(row_count(&view, "extruder"), 0);
    }

    #[test]
    fn another_printer_forgets_the_rows() {
        let view = rows_at_the_extruder_and_the_gate();
        view.set_measure_speed(Some(10.0));
        let running = extruded(&view, "extruder");

        view.forget();

        assert_eq!((row_count(&view, "extruder"), row_count(&view, "0")), (0, 0));
        assert!(!view.run_finished(&running), "the start belonged to the other printer");
        assert_eq!(view.inputs.borrow().measure_speed, Some(10.0), "the speed is a setting");
    }

    #[test]
    fn a_rest_and_the_speed_are_entered_by_their_keys() {
        let view = rows_at_the_extruder_and_the_gate();
        let id = view.inputs.borrow().measurements.of("0")[0].id;
        let rest = |view: &SetupView, target: &str| view.inputs.borrow().measurements.of(target)[0].left;

        assert_eq!(view.keep_input(&measure_of("0"), &format!("left:{id}"), 41.5), None);
        assert_eq!((rest(&view, "0"), rest(&view, "extruder")), (Some(41.5), None));
        assert_eq!(view.keep_input(&measure_of("0"), "measure_speed", 3.0), Some(3.0));
        assert_eq!(view.keep_input(&measure_of("0"), "mark_at", 500.0), None);
        let inputs = view.inputs.borrow();
        assert_eq!(inputs.measure_speed, Some(3.0));
        assert_eq!(inputs.numbers.values().copied().collect::<Vec<_>>(), [500.0]);
    }

    #[test]
    fn only_an_extruder_is_heated() {
        let (setup, status) = (gear_setup(), gear_status());
        let helpers = catalog(&setup, &status);
        let helper = the_helper(&setup, &status, HelperId::RotationDistance);
        let results = SetupResults::default();
        let context = Context {
            setup: &setup,
            status: &status,
            pending: pending_steps(&setup, &status),
            results: &results,
            now: &now(),
        };
        let steps = |target: &str| {
            step_items(&helper, target, &context)
                .iter()
                .map(|step| (step.number, step.title.to_string()))
                .collect::<Vec<_>>()
        };
        assert_eq!(steps("extruder"), [(1, "Heat".into()), (2, "Measure".into())]);
        assert_eq!(steps("0"), [(1, "Measure".into())]);
        assert_eq!(steps("lane1"), [(1, "Measure".into())]);

        let heat = |target: &str| Choice { step: "heat".into(), ..measure_of(target) };
        assert_eq!(corrected(&setup, &helpers, heat("extruder1")), heat("extruder1"));
        assert_eq!(corrected(&setup, &helpers, heat("0")), measure_of("0"));
        let view = SetupView::default();
        let command = view.command_for(heat("0"), &setup, &status, &results, "extrude");
        assert!(command.is_some(), "the buttons are those of the step shown: {command:?}");
    }

    #[test]
    fn rotation_distance_names_its_gears_and_counts_them_until_one_has_a_result() {
        let (setup, status) = (gear_setup(), gear_status());
        let helper = the_helper(&setup, &status, HelperId::RotationDistance);
        let item = |results: &SetupResults, setup: &Setup, status: &PrinterStatus| {
            let items = helper_items(&catalog(setup, status), status, results, &now());
            items.into_iter().find(|item| item.key == "rotation_distance").unwrap()
        };
        let mut results = SetupResults::default();
        let shown = item(&results, &setup, &status);
        assert_eq!(
            (shown.group.as_str(), shown.title.as_str(), shown.state.as_str()),
            ("Hardware", "Rotation distance", "5 gears")
        );
        let one = Setup { extruders: setup.extruders[..1].to_vec(), ..Setup::default() };
        assert_eq!(item(&results, &one, &PrinterStatus::default()).state, "1 gear");

        let key = ResultKey { helper: HelperId::RotationDistance, step: StepId::Measure, target: Some("0".into()) };
        results.0.insert(key, result(at(12, 7), &[("rotation_distance", "22.1625")]));
        assert_eq!(item(&results, &setup, &status).state, "12:43");

        let labels: Vec<String> =
            helper.targets.iter().map(|target| target_label(Some(&helper), &setup, &status, target)).collect();
        assert_eq!(labels, ["extruder", "extruder1", "Gate 0", "Gate 1", "lane1"]);
    }
}
