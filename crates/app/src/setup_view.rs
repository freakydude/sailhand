//! Actions › Setup: the helper list, the steps of the open helper with their last results, and the values shown
//! beside the config. The core decides what exists and what is locked (`domain::setup`); this formats it.

use crate::calibration_view::screw_item;
use crate::format;
use crate::history_view::label;
use crate::items::replace_rows;
use crate::setup_detail;
use crate::{
    AppWindow, Printer, ScrewItem, SetupActionItem, SetupHelperItem, SetupInputItem, SetupNav, SetupStepItem,
    SetupValueItem,
};
use chrono::{DateTime, Local, TimeZone};
use sailhand_core::Command;
use sailhand_core::domain::pid_tuning::PidTuning;
use sailhand_core::domain::setup::catalog::DELTA_RADIUS;
use sailhand_core::domain::setup::endstop_phase::RANGE_SUFFIX;
use sailhand_core::domain::setup::extruder::{
    EXTRUDED_VALUE, LENGTH_VALUE, MARK_VALUE, ROTATION_DECIMALS, ROTATION_DISTANCE_VALUE,
};
use sailhand_core::domain::setup::hardware::PROBE_VALUE;
use sailhand_core::domain::setup::load_cell::{
    CAPACITY_VALUE, CONFIGURED_RATE_VALUE, ERRORS_VALUE, GOOD_VALUE, MEASURED_RATE_VALUE, OVERFLOWS_VALUE,
    RANGE_MAX_VALUE, RANGE_MIN_VALUE, SATURATED_VALUE, TAPS_VALUE, TIMED_OUT_VALUE, UNIQUE_VALUE, YES,
};
use sailhand_core::domain::setup::probe::{
    NOZZLE_X_VALUE, NOZZLE_Y_VALUE, PROBE_X_VALUE, PROBE_Y_VALUE, RANGE_VALUE, X_OFFSET_VALUE, Y_OFFSET_VALUE,
    xy_offset,
};
use sailhand_core::domain::setup::resonance::{MAX_ACCEL_VALUE, SHAPER_FREQ_VALUE, SHAPER_TYPE_VALUE};
use sailhand_core::domain::setup::stored_screws;
use sailhand_core::domain::setup::{
    Availability, Group, Helper, HelperId, InputId, InputKey, ResultKey, SetupResults, Step, StepDetail, StepId,
    StepInputs, StepResult, TABLE_SHIFT, TAP_Z_OFFSET, Z_OFFSET_SECTIONS, catalog, eddy_step_values, find_action,
    is_eddy_section, mesh_profile_not_loaded, offers_tap_offset, step_detail,
};
use sailhand_core::domain::setup::{DRIFT_MIN_TEMP, DRIVE_CURRENT, TABLE_RANGE, TAP_THRESHOLD};
use sailhand_core::sources::PrinterStatus;
use sailhand_core::sources::klipper::label as klipper_label;
use sailhand_core::sources::klipper::tuning::TuningKey;
use sailhand_core::sources::klipper::{Leveling, ScrewAdjustment, Setup, ZReference};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::fmt::Display;
use std::rc::Rc;

const LOCKED_TEXT: &str = "Locked during a print";
const PENDING_TEXT: &str = "pending";
const NAME_SEPARATOR: char = '/';
/// The Eddy probe's table option (`probe_eddy_current.py` `_save_calibration`).
const EDDY_TABLE: &str = "calibrate";
/// Name of the babystep in a step line (the value of `SET_GCODE_OFFSET Z`).
const BABYSTEP: &str = "babystep";
const TRIGGERED: &str = "TRIGGERED";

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
    output: Rc<VecModel<SharedString>>,
    /// The macros the open step's scripts call: their newest run is the step's console output.
    output_macros: RefCell<Vec<String>>,
    inputs: RefCell<StepInputs>,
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
        printer.set_setup_output(ModelRc::from(self.output.clone()));
    }

    /// Shows what this printer offers and corrects the choice where it points at something that is gone.
    pub fn show(&self, window: &AppWindow, setup: &Setup, status: &PrinterStatus, results: &SetupResults) {
        let helpers = catalog(setup, status);
        let nav = window.global::<SetupNav>();
        let chosen =
            Choice { helper: nav.get_helper().into(), step: nav.get_step().into(), target: nav.get_target().into() };
        let choice = corrected(&helpers, chosen.clone());
        if choice != chosen {
            nav.set_helper(choice.helper.as_str().into());
            nav.set_step(choice.step.as_str().into());
            nav.set_target(choice.target.as_str().into());
        }
        let now = Local::now();
        replace_rows(&self.helpers, helper_items(&helpers, status, results, &now));
        let open = helpers.iter().find(|helper| helper.id.key() == choice.helper);
        let context = Context { setup, status, results, now: &now };
        let (steps, values, targets) = match open {
            Some(helper) => (
                step_items(helper, &choice.target, &context),
                value_items(helper, &choice, &context),
                helper.targets.clone(),
            ),
            None => Default::default(),
        };
        let detail = open.map(|helper| self.detail(helper, &choice, setup, status, results)).unwrap_or_default();
        // What the core worked out is the step's answer; the measured values behind it follow.
        let computed = detail.computed.iter().map(|(name, value)| computed_item(name, value, setup, &choice.target));
        let values: Vec<SetupValueItem> = computed.chain(values).collect();
        replace_rows(&self.actions, detail.actions.iter().map(setup_detail::action_item).collect());
        replace_rows(&self.input_fields, detail.inputs.iter().map(setup_detail::input_item).collect());
        replace_rows(&self.notes, detail.notes.iter().map(|note| setup_detail::note_text(*note).into()).collect());
        *self.output_macros.borrow_mut() = detail.script_macros();
        let (screws, measured) = screw_rows(&context);
        replace_rows(&self.screws, screws.iter().map(screw_item).collect());
        let printer = window.global::<Printer>();
        printer.set_setup_screws_measured(measured.into());
        printer.set_setup_has_config(values.iter().any(|value| !value.config.is_empty()));
        printer.set_z_offset_tap(offers_tap_offset(setup, status));
        replace_rows(&self.steps, steps);
        replace_rows(&self.values, values);
        let readable = open.is_some_and(|helper| helper.id == HelperId::LoadCell);
        let labels = targets
            .iter()
            .map(|object| if readable { klipper_label(object) } else { label(status, object) }.into())
            .collect();
        replace_rows(&self.targets, targets.into_iter().map(Into::into).collect());
        replace_rows(&self.target_labels, labels);
    }

    /// The macros whose newest run is the open step's console output.
    pub fn output_macros(&self) -> Vec<String> {
        self.output_macros.borrow().clone()
    }

    /// The console lines of the open step's newest run.
    pub fn show_output(&self, lines: Vec<String>) {
        replace_rows(&self.output, lines.into_iter().map(Into::into).collect());
    }

    /// Keeps a number entered at the open step; an unknown key or a step without helper is ignored.
    pub fn set_input(&self, window: &AppWindow, key: &str, value: f64) {
        let nav = window.global::<SetupNav>();
        let (Some(input), Some(helper), Some(step)) =
            (InputId::from_key(key), HelperId::from_key(&nav.get_helper()), StepId::from_key(&nav.get_step()))
        else {
            return;
        };
        let target = Some(nav.get_target().to_string()).filter(|target| !target.is_empty());
        self.inputs.borrow_mut().0.insert(InputKey { helper, step, target, input }, value);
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
        let nav = window.global::<SetupNav>();
        let choice =
            Choice { helper: nav.get_helper().into(), step: nav.get_step().into(), target: nav.get_target().into() };
        let helpers = catalog(setup, status);
        let helper = helpers.iter().find(|helper| helper.id.key() == choice.helper)?;
        let detail = self.detail(helper, &choice, setup, status, results);
        let action = find_action(&detail, key)?;
        (action.availability == Availability::Ready).then(|| action.command.clone())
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
        helper
            .steps
            .iter()
            .find(|step| step.id.key() == choice.step)
            .map(|step| step_detail(setup, status, helper, step, &choice.target, &inputs, results))
            .unwrap_or_default()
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

/// The choice with what is gone left out: an unknown helper means the list, an unknown step the first one, an
/// unknown target the first one (none for a helper without targets).
fn corrected(helpers: &[Helper], mut choice: Choice) -> Choice {
    let Some(helper) = helpers.iter().find(|helper| helper.id.key() == choice.helper) else {
        return Choice::default();
    };
    if !helper.steps.iter().any(|step| step.id.key() == choice.step) {
        choice.step = helper.steps.first().map(|step| step.id.key().to_owned()).unwrap_or_default();
    }
    if !helper.targets.contains(&choice.target) {
        choice.target = helper.targets.first().cloned().unwrap_or_default();
    }
    choice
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

fn helper_title(helper: HelperId) -> &'static str {
    match helper {
        HelperId::Heaters => "Heaters",
        HelperId::ZHeight => "Z height",
        HelperId::EddyProbe => "Eddy probe",
        HelperId::Leveling => "Leveling",
        HelperId::BedMesh => "Bed mesh",
        HelperId::Extruder => "Extruder",
        HelperId::Resonances => "Resonances",
        HelperId::HardwareCheck => "Check",
        HelperId::Probe => "Probe",
        HelperId::LoadCell => "Load cell",
        HelperId::EndstopPhase => "Endstop phase",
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
        HelperId::Heaters => match helper.targets.len() {
            1 => "1 heater".to_owned(),
            count => format!("{count} heaters"),
        },
        HelperId::BedMesh => match status.calibration.bed_mesh.as_ref().map(|mesh| mesh.active.as_str()) {
            Some(active) if !active.is_empty() => active.to_owned(),
            _ if mesh_profile_not_loaded(status) => "Profile not loaded".to_owned(),
            _ => "No mesh loaded".to_owned(),
        },
        other => results.latest_of(other).map(|result| time_text(result.at, now)).unwrap_or_default(),
    }
}

/// `12:43` for a time today, else `Dec 7`.
fn time_text<Tz: TimeZone>(at: i64, now: &DateTime<Tz>) -> String
where
    Tz::Offset: Display,
{
    let Some(at) = DateTime::from_timestamp(at, 0).map(|at| at.with_timezone(&now.timezone())) else {
        return String::new();
    };
    if at.date_naive() == now.date_naive() { at.format("%H:%M").to_string() } else { at.format("%b %-d").to_string() }
}

fn step_title(step: StepId, setup: &Setup) -> &'static str {
    match step {
        StepId::Home => "Home",
        StepId::PaperTest => "Paper test",
        StepId::FirstLayer => "First layer",
        StepId::ApplyOffset => "Apply offset",
        StepId::DriveCurrent => "Drive current",
        StepId::FirstSetup => "First setup",
        StepId::ZHeights => "Z heights",
        StepId::TapThreshold => "Tap",
        StepId::Drift => "Drift",
        StepId::Level if setup.leveling == Some(Leveling::QuadGantry) => "Quad gantry level",
        StepId::Level => "Z tilt",
        StepId::MeasureScrews => "Measure screws",
        StepId::AdjustScrews => "Adjust screws",
        StepId::AxisTwist => "Axis twist",
        StepId::MeasureMesh => "Measure",
        StepId::MeshProfiles => "Profiles",
        StepId::Tune => "Tune",
        StepId::Heat => "Heat",
        StepId::Extrude => "Extrude",
        StepId::RotationDistance => "Rotation distance",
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
    }
}

fn step_items<Tz: TimeZone>(helper: &Helper, target: &str, context: &Context<Tz>) -> Vec<SetupStepItem>
where
    Tz::Offset: Display,
{
    helper
        .steps
        .iter()
        .enumerate()
        .map(|(index, step)| {
            if step.id == StepId::FirstLayer {
                return live_babystep_item(index, step, context);
            }
            let stored = context.results.get(&result_key(helper, step.id, target));
            let live = own_live_values(helper, step, target, context);
            SetupStepItem {
                key: step.id.key().into(),
                number: i32::try_from(index + 1).unwrap_or(i32::MAX),
                title: step_title(step.id, context.setup).into(),
                result: match stored {
                    _ if differs(&live, stored) => PENDING_TEXT.to_owned(),
                    Some(result) => result_text(step.id, result),
                    None => String::new(),
                }
                .into(),
                time: stored
                    .filter(|_| !differs(&live, stored))
                    .map(|result| time_text(result.at, context.now))
                    .unwrap_or_default()
                    .into(),
                available: step.availability == Availability::Ready,
                lock: lock_text(step).into(),
                hint: step.macro_hint.as_ref().map(|name| format!("Runs your macro {name}")).unwrap_or_default().into(),
            }
        })
        .collect()
}

/// The other step of Z height whose result lands in the same option.
fn z_value_sibling(step: StepId) -> Option<StepId> {
    match step {
        StepId::PaperTest => Some(StepId::ApplyOffset),
        StepId::ApplyOffset => Some(StepId::PaperTest),
        _ => None,
    }
}

/// The first layer keeps no result: its line shows the babystep while there is one.
fn live_babystep_item<Tz: TimeZone>(index: usize, step: &Step, context: &Context<Tz>) -> SetupStepItem {
    let babystep = context.status.motion.homing_origin[2];
    SetupStepItem {
        key: step.id.key().into(),
        number: i32::try_from(index + 1).unwrap_or(i32::MAX),
        title: step_title(step.id, context.setup).into(),
        result: if babystep == 0.0 { String::new() } else { format!("{BABYSTEP} {babystep:.3}") }.into(),
        time: SharedString::new(),
        available: step.availability == Availability::Ready,
        lock: lock_text(step).into(),
        hint: step.macro_hint.as_ref().map(|name| format!("Runs your macro {name}")).unwrap_or_default().into(),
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
        Availability::NeedsInput => "",
    }
}

/// The short line of a step in the list.
fn result_text(step: StepId, result: &StepResult) -> String {
    let value = |name: &str| {
        result.values.iter().find(|(key, _)| key.eq_ignore_ascii_case(name)).map(|(_, value)| value.as_str())
    };
    match step {
        StepId::Tune => value("pid_kp").map(|kp| format!("Kp {kp}")).unwrap_or_default(),
        StepId::MeasureMesh => match (value("profile"), value("range")) {
            (Some(profile), Some(range)) => format!("{profile} · {range} mm"),
            _ => String::new(),
        },
        StepId::MeasureScrews => format!("{} screws", result.values.len()),
        // The span of the heights alone: the point count beside it does not fit the list.
        StepId::ZHeights => value(TABLE_RANGE).map(height_span).unwrap_or_default(),
        // The long option names do not fit the list: the step's title or one word stands for them.
        StepId::DriveCurrent => value(DRIVE_CURRENT).map(str::to_owned).unwrap_or_default(),
        StepId::TapThreshold => {
            value(TAP_THRESHOLD).map(|threshold| format!("Threshold {threshold}")).unwrap_or_default()
        }
        StepId::Drift => value(DRIFT_MIN_TEMP)
            .and_then(|celsius| celsius.parse::<f64>().ok())
            .map(|celsius| format!("from {}", format::temperature(celsius, 1)))
            .unwrap_or_default(),
        StepId::AxisTwist => twist_text(value("z_compensations"), "X")
            .or_else(|| twist_text(value("zy_compensations"), "Y"))
            .unwrap_or_default(),
        StepId::Level => "applied".to_owned(),
        StepId::Extrude => match (number(value(LENGTH_VALUE)), value(ROTATION_DISTANCE_VALUE)) {
            (Some(length), Some(used)) => format!("{} at {}", format::path_distance(length), rotation(used)),
            _ => String::new(),
        },
        StepId::RotationDistance => value(ROTATION_DISTANCE_VALUE).map(rotation).unwrap_or_default(),
        StepId::Accelerometer => result
            .values
            .iter()
            .filter_map(|(_, noise)| noise.parse::<f64>().ok())
            .reduce(f64::max)
            .map(|noise| format!("noise {noise:.0}"))
            .unwrap_or_default(),
        StepId::Shaper => ["x", "y"]
            .iter()
            .filter_map(|axis| {
                let shaper = value(&format!("{SHAPER_TYPE_VALUE}_{axis}"))?;
                Some(format!("{} {shaper}", axis.to_ascii_uppercase()))
            })
            .collect::<Vec<_>>()
            .join(" · "),
        StepId::Endstops => endstops_text(result),
        StepId::ProbeCheck => value(PROBE_VALUE).map(state_text).unwrap_or_default(),
        StepId::ProbeAccuracy => number(value(RANGE_VALUE))
            .map(|range| format!("Range {}", format::mesh_deviation(range)))
            .unwrap_or_default(),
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
        StepId::Diagnose => match number(value(ERRORS_VALUE)) {
            Some(0.0) => "No errors".to_owned(),
            Some(errors) => counted(errors, "error"),
            None => String::new(),
        },
        StepId::TestTap => match (number(value(TAPS_VALUE)), value(TIMED_OUT_VALUE)) {
            (Some(taps), Some(YES)) => format!("Timed out after {}", counted(taps, "tap")),
            (Some(taps), _) => counted(taps, "tap"),
            _ => String::new(),
        },
        StepId::PhaseReport => match result.values.iter().filter(|(name, _)| !name.ends_with(RANGE_SUFFIX)).count() {
            0 => "No phases yet".to_owned(),
            steppers => counted(steppers as f64, "stepper"),
        },
        StepId::Calibrate => "Calibrated".to_owned(),
        StepId::BedTilt => "Tilt measured".to_owned(),
        StepId::DeltaCalibrate => number(value(DELTA_RADIUS))
            .map(|radius| format!("delta_radius {}", format::axis_position(radius)))
            .unwrap_or_else(|| "Measured".to_owned()),
        StepId::PhaseCalibrate => result
            .values
            .iter()
            .map(|(stepper, phase)| format!("{} {phase}", klipper_label(stepper)))
            .collect::<Vec<_>>()
            .join(" · "),
        _ => result.values.first().map(|(name, value)| format!("{name} {value}")).unwrap_or_default(),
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
    number(Some(text)).map(|value| format!("{value:.ROTATION_DECIMALS$}")).unwrap_or_else(|| text.to_owned())
}

/// The lowest and highest height of an Eddy table as the core keeps them, `0.500-4.000`.
fn height_span(range: &str) -> String {
    let heights = range.split_once('-').and_then(|(low, high)| Some((low.parse().ok()?, high.parse().ok()?)));
    heights.map_or_else(|| range.to_owned(), |(low, high)| format::height_span(low, high))
}

/// A value the core worked out for the open step, with the configured one beside it where there is one.
fn computed_item(name: &str, value: &str, setup: &Setup, target: &str) -> SetupValueItem {
    let parsed = number(Some(value));
    let (shown_name, shown) = match name {
        MARK_VALUE => ("Mark", parsed.map(format::path_distance)),
        LENGTH_VALUE => ("Length", parsed.map(format::path_distance)),
        EXTRUDED_VALUE => ("Extruded", parsed.map(format::path_distance)),
        MAX_ACCEL_VALUE => (name, parsed.map(format::acceleration)),
        // The probe's offsets go into the config as Klipper writes them: name and number as they are.
        X_OFFSET_VALUE | Y_OFFSET_VALUE => (name, None),
        _ if name.starts_with(SHAPER_FREQ_VALUE) => (name, parsed.map(format::frequency)),
        _ => (name, None),
    };
    let config = match name {
        ROTATION_DISTANCE_VALUE => setup
            .extruders
            .iter()
            .find(|extruder| extruder.name == target)
            .map(|extruder| rotation(&extruder.rotation_distance.to_string())),
        MAX_ACCEL_VALUE => setup.tuning.get(TuningKey::MaxAccel, "").map(format::acceleration),
        X_OFFSET_VALUE => setup.probe_xy_offset.map(|[x, _]| format!("{x:.3}")),
        Y_OFFSET_VALUE => setup.probe_xy_offset.map(|[_, y]| format!("{y:.3}")),
        _ => None,
    };
    SetupValueItem {
        name: shown_name.into(),
        result: shown
            .unwrap_or_else(|| if name == ROTATION_DISTANCE_VALUE { rotation(value) } else { value.to_owned() })
            .into(),
        active: SharedString::new(),
        config: config.unwrap_or_default().into(),
    }
}

/// `X · 3 points` from the list of compensations of an axis.
fn twist_text(compensations: Option<&str>, axis: &str) -> Option<String> {
    compensations.map(|list| format!("{axis} · {} points", list.split(',').count()))
}

/// [`live_values`] without what the other Z height step found: the paper test and applying write the same option.
fn own_live_values<Tz: TimeZone>(
    helper: &Helper,
    step: &Step,
    target: &str,
    context: &Context<Tz>,
) -> Vec<(String, String)> {
    let live = live_values(helper, step, target, context);
    let sibling = z_value_sibling(step.id).and_then(|other| context.results.get(&result_key(helper, other, target)));
    if sibling.is_some() && !differs(&live, sibling) { Vec::new() } else { live }
}

/// What the printer holds for `SAVE_CONFIG` now for this step, as (name, value); the values the step shows first.
fn live_values<Tz: TimeZone>(
    helper: &Helper,
    step: &Step,
    target: &str,
    context: &Context<Tz>,
) -> Vec<(String, String)> {
    let pending = &context.status.calibration.pending;
    let section_options = |matches: &dyn Fn(&str) -> bool| {
        pending
            .iter()
            .find(|pending| matches(&pending.section))
            .and_then(|pending| pending.options.clone())
            .unwrap_or_default()
    };
    match step.id {
        StepId::PaperTest => section_options(&|section| Z_OFFSET_SECTIONS.contains(&section)),
        StepId::ApplyOffset => {
            let mut values = section_options(&|section| Z_OFFSET_SECTIONS.contains(&section));
            values.extend(applied_eddy_values(context.status));
            values
        }
        StepId::DriveCurrent | StepId::ZHeights | StepId::TapThreshold => {
            // An applied babystep waits in the same section but belongs to Z height.
            let shifted = applied_eddy_values(context.status).iter().any(|(name, _)| name == TABLE_SHIFT);
            let mut values = section_options(&|section| is_eddy_section(context.setup, section));
            values.retain(|(option, _)| !(shifted && option == EDDY_TABLE));
            eddy_step_values(step.id, &values)
        }
        StepId::Tune if helper.targets.iter().any(|candidate| candidate == target) => {
            match PidTuning::of(context.status, target).and_then(|tuning| tuning.pending) {
                Some(values) => vec![
                    ("Kp".to_owned(), format!("{:.3}", values.kp)),
                    ("Ki".to_owned(), format!("{:.3}", values.ki)),
                    ("Kd".to_owned(), format!("{:.3}", values.kd)),
                ],
                None => Vec::new(),
            }
        }
        _ => Vec::new(),
    }
}

/// What an applied babystep left in the Eddy probe's section: the shift of its table, a new `tap_z_offset`.
fn applied_eddy_values(status: &PrinterStatus) -> Vec<(String, String)> {
    let Some(eddy) = status.calibration.eddy.as_ref() else { return Vec::new() };
    let section = eddy.section();
    let shift = eddy.table_shift.map(|shift| (TABLE_SHIFT.to_owned(), format!("{shift:.3}")));
    let tap = status
        .calibration
        .pending
        .iter()
        .filter(|pending| pending.section.eq_ignore_ascii_case(&section))
        .flat_map(|pending| pending.options.iter().flatten())
        .find(|(option, _)| option == TAP_Z_OFFSET)
        .cloned();
    shift.into_iter().chain(tap).collect()
}

/// Whether the values waiting now are others than the result kept (or there is none): they came while Sailhand did
/// not watch.
fn differs(live: &[(String, String)], stored: Option<&StepResult>) -> bool {
    let plain = |name: &str| name.to_ascii_lowercase().trim_start_matches("pid_").to_owned();
    live.iter().any(|(name, value)| {
        !stored.is_some_and(|result| {
            result.values.iter().any(|(kept, old)| plain(kept) == plain(name) && old.trim() == value.trim())
        })
    })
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
    let measured =
        if screws.is_empty() { String::new() } else { format!("Measured {}", time_text(result.at, context.now)) };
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
    value.map(|value| format!("{value:.3}")).unwrap_or_default()
}

/// The configured value a step of Z height compares with before it has a result; none for an Eddy table, which no
/// single value describes.
fn z_config_name(setup: &Setup, status: &PrinterStatus, step: StepId) -> Option<&'static str> {
    match setup.z_reference()? {
        ZReference::Probe => Some("z_offset"),
        ZReference::Endstop => Some("position_endstop"),
        ZReference::Eddy => (step == StepId::ApplyOffset && offers_tap_offset(setup, status)).then_some(TAP_Z_OFFSET),
    }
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
        StepId::Endstops
            | StepId::ProbeCheck
            | StepId::ProbeAccuracy
            | StepId::ProbeOffset
            | StepId::Diagnose
            | StepId::TestTap
            | StepId::PhaseReport
    ) {
        return result_rows(step.id, helper, choice, context);
    }
    if !matches!(
        step.id,
        StepId::PaperTest
            | StepId::ApplyOffset
            | StepId::DriveCurrent
            | StepId::ZHeights
            | StepId::TapThreshold
            | StepId::MeasureMesh
    ) {
        return Vec::new();
    }
    let mut values = own_live_values(helper, step, &choice.target, context);
    if values.is_empty() {
        let stored = context.results.get(&result_key(helper, step.id, &choice.target));
        values = stored.map(|result| result.values.clone()).unwrap_or_default();
    }
    if values.is_empty() && matches!(step.id, StepId::PaperTest | StepId::ApplyOffset) {
        // Nothing found yet: the configured value stands alone.
        let name = z_config_name(context.setup, context.status, step.id);
        if let Some(name) = name.filter(|name| !config_value(context.setup, context.status, name).is_empty()) {
            values.push((name.to_owned(), String::new()));
        }
    }
    let config = |name: &str| config_value(context.setup, context.status, name);
    values.iter().map(|(name, value)| item(name, value, &config(name))).collect()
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
    let value_of = |name: &str| stored.values.iter().find(|(key, _)| key == name).map(|(_, value)| value.as_str());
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
                StepId::ProbeAccuracy => {
                    (capitalised_name(name), measured(parsed.map(format::mesh_deviation)), String::new())
                }
                StepId::ProbeOffset => {
                    (position_name(name)?, measured(parsed.map(format::axis_position)), String::new())
                }
                StepId::Diagnose => {
                    let (shown_name, shown) = diagnosis_row(name, value, parsed, value_of(RANGE_MAX_VALUE))?;
                    let config = if name == MEASURED_RATE_VALUE {
                        value_of(CONFIGURED_RATE_VALUE).unwrap_or_default().to_owned()
                    } else {
                        String::new()
                    };
                    (shown_name, shown, config)
                }
                StepId::TestTap => (capitalised_name(name), value.clone(), String::new()),
                StepId::PhaseReport => phase_row(name, value, stored)?,
                _ => return None,
            };
            Some(row(shown_name, shown, config))
        })
        .collect()
}

/// `standard_deviation` as `Standard deviation`.
fn capitalised_name(name: &str) -> String {
    let mut words = name.replace('_', " ");
    if let Some(first) = words.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    words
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

/// The load cell's diagnosis: a name and a value per line (the samples are good plus saturated, the range one row); the configured rate stands beside the measured one.
fn diagnosis_row(name: &str, value: &str, parsed: Option<f64>, range_max: Option<&str>) -> Option<(String, String)> {
    let share = || parsed.map(format::range_share).unwrap_or_else(|| value.to_owned());
    let row = |name: &str, shown: String| Some((name.to_owned(), shown));
    match name {
        ERRORS_VALUE => row("Errors", value.to_owned()),
        OVERFLOWS_VALUE => row("Overflows", value.to_owned()),
        MEASURED_RATE_VALUE => row("Samples per second", value.to_owned()),
        GOOD_VALUE => row("Good samples", value.to_owned()),
        SATURATED_VALUE => row("Saturated samples", value.to_owned()),
        UNIQUE_VALUE => row("Unique values", value.to_owned()),
        RANGE_MIN_VALUE => {
            let high = number(range_max).map(format::range_share).unwrap_or_default();
            let low = share();
            row("Range", format!("{} – {high}", low.trim_end_matches(" %")))
        }
        CAPACITY_VALUE => row("Of capacity", share()),
        _ => None,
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
        .map(|(_, range)| format!("{value} ({range})"))
        .unwrap_or_else(|| value.to_owned());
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
            .map(|(_, value)| value.clone())
            .unwrap_or_default()
    };
    let pending = tuning.and_then(|tuning| tuning.pending);
    let row = |name: &str, key: &str, found: Option<f64>, config: Option<f64>| SetupValueItem {
        name: name.into(),
        result: found.map(|value| format!("{value:.3}")).unwrap_or_else(|| kept(key)).into(),
        active: SharedString::new(),
        config: config.map(|value| format!("{value:.3}")).unwrap_or_default().into(),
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
    use sailhand_core::sources::klipper::{
        CalibrationSetup, ExtruderConfig, Heater, PendingSection, PidValues, ProbeKind,
    };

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
        let setup = Setup { extruders: vec![extruder], ..Setup::default() };
        let mark = computed_item(MARK_VALUE, "120", &setup, "extruder");
        assert_eq!((mark.name.as_str(), mark.result.as_str()), ("Mark", format::path_distance(120.0).as_str()));
        let rotation = computed_item(ROTATION_DISTANCE_VALUE, "21.999", &setup, "extruder");
        assert_eq!((rotation.result.as_str(), rotation.config.as_str()), ("21.999", "22.679"));
        let frequency = computed_item("shaper_freq_x", "53.8", &setup, "");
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
        assert_eq!(line(StepId::ProbeAccuracy, &[("range", "0.014999")]), "Range 0.015 mm");
        assert_eq!(line(StepId::Diagnose, &[("errors", "0")]), "No errors");
        assert_eq!(line(StepId::Diagnose, &[("errors", "3")]), "3 errors");
        assert_eq!(line(StepId::TestTap, &[("taps", "3"), ("timed_out", "no")]), "3 taps");
        assert_eq!(line(StepId::TestTap, &[("taps", "2"), ("timed_out", "yes")]), "Timed out after 2 taps");
        assert_eq!(line(StepId::PhaseReport, &[]), "No phases yet");
        let phases = [("stepper_z", "7/64"), ("stepper_z range", "6-8")];
        assert_eq!(line(StepId::PhaseReport, &phases), "1 stepper");
        assert_eq!(
            line(StepId::PhaseCalibrate, &[("stepper_z", "7/64"), ("stepper_z1", "12/64")]),
            "Stepper Z 7/64 · Stepper Z1 12/64"
        );
    }

    #[test]
    fn the_result_rows_name_each_value_and_put_the_phase_range_beside_it() {
        let calibration = CalibrationSetup { endstop_phase: true, ..CalibrationSetup::default() };
        let setup = Setup { probe: true, probe_kind: Some(ProbeKind::Probe), calibration, ..Setup::default() };
        let status = PrinterStatus::default();
        let mut results = SetupResults::default();
        let key = |helper, step| ResultKey { helper, step, target: None };
        let phases = [("stepper_z", "7/64"), ("stepper_z range", "6-8")];
        results.0.insert(key(HelperId::EndstopPhase, StepId::PhaseReport), result(at(12, 7), &phases));
        let accuracy = [("range", "0.014999"), ("standard_deviation", "0.004225")];
        results.0.insert(key(HelperId::Probe, StepId::ProbeAccuracy), result(at(12, 7), &accuracy));
        let context = Context { setup: &setup, status: &status, results: &results, now: &now() };
        let rows = |helper_id, step: &str| {
            let helper = the_helper(&setup, &status, helper_id);
            let choice = Choice { helper: helper_id.key().into(), step: step.into(), target: String::new() };
            value_items(&helper, &choice, &context)
                .iter()
                .map(|row| (row.name.to_string(), row.result.to_string()))
                .collect::<Vec<_>>()
        };
        assert_eq!(rows(HelperId::EndstopPhase, "phase_report"), [("Stepper Z".into(), "7/64 (6-8)".into())]);
        assert_eq!(
            rows(HelperId::Probe, "probe_accuracy"),
            [("Range".into(), "0.015 mm".into()), ("Standard deviation".into(), "0.004 mm".into())]
        );
    }

    #[test]
    fn steps_show_the_last_result_and_its_time() {
        let setup = z_height_setup();
        let status = PrinterStatus::default();
        let mut results = SetupResults::default();
        let key = ResultKey { helper: HelperId::ZHeight, step: StepId::PaperTest, target: None };
        results.0.insert(key.clone(), result(at(12, 7), &[("z_offset", "0.550")]));
        let helper = the_helper(&setup, &status, HelperId::ZHeight);
        let context = Context { setup: &setup, status: &status, results: &results, now: &now() };

        let steps = step_items(&helper, "", &context);

        let paper = steps.iter().find(|step| step.key == "paper_test").unwrap();
        assert_eq!((paper.time.as_str(), paper.result.as_str()), ("12:43", "z_offset 0.550"));
        results.0.insert(key, result(at(12, 5), &[("z_offset", "0.550")]));
        let context = Context { setup: &setup, status: &status, results: &results, now: &now() };
        let steps = step_items(&helper, "", &context);
        assert_eq!(steps.iter().find(|step| step.key == "paper_test").unwrap().time.as_str(), "Dec 5");
        assert_eq!(steps[0].time.as_str(), "", "a step without a result shows no time");
    }

    #[test]
    fn pid_values_show_found_beside_config() {
        let status = heater_status(vec![pending_pid("23.104")]);
        let setup = Setup::default();
        let results = SetupResults::default();
        let context = Context { setup: &setup, status: &status, results: &results, now: &now() };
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
        let context = Context { setup: &setup, status: &status, results: &results, now: &now() };
        assert_eq!(step_items(&helper, "extruder", &context)[0].result.as_str(), PENDING_TEXT);
        let same = [("pid_Kp", "23.104"), ("pid_Ki", "1.152"), ("pid_Kd", "115.840")];
        results.0.insert(key, result(at(12, 5), &same));
        let context = Context { setup: &setup, status: &status, results: &results, now: &now() };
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
            let context = Context { setup: &setup, status, results: &results, now: &now() };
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
            let context = Context { setup: &setup, status, results: &results, now: &now() };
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
        let context = Context { setup: &setup, status: &status, results: &results, now: &now() };
        let steps = step_items(&helper, "", &context);
        let line = |key: &str| steps.iter().find(|step| step.key == key).unwrap().result.to_string();
        assert_eq!((line("paper_test").as_str(), line("apply_offset").as_str()), ("z_offset 1.800", ""));
    }

    #[test]
    fn the_first_layer_line_shows_the_babystep_while_there_is_one() {
        let setup = z_height_setup();
        let mut status = PrinterStatus::default();
        let results = SetupResults::default();
        let helper = the_helper(&setup, &status, HelperId::ZHeight);
        let line = |status: &PrinterStatus| {
            let context = Context { setup: &setup, status, results: &results, now: &now() };
            step_items(&helper, "", &context).into_iter().find(|step| step.key == "first_layer").unwrap().result
        };
        assert_eq!(line(&status).as_str(), "");
        status.motion.homing_origin[2] = -0.05;
        assert_eq!(line(&status).as_str(), "babystep -0.050");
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
        let context = Context { setup: &setup, status: &status, results: &results, now: &now() };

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

        let corrected = corrected(&helpers, choice);

        assert_eq!(corrected, Choice { helper: "heaters".into(), step: "tune".into(), target: "extruder".into() });
        let unknown = Choice { helper: "bed_mesh".into(), ..Choice::default() };
        assert_eq!(super::corrected(&helpers, unknown), Choice::default(), "a helper this printer lacks is the list");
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
}
