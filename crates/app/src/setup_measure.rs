//! The step Measure of Actions › Setup › Rotation distance: shows the rows, the speed, the rotation distance and the run
//! of the open gear. The core works out every value.

use crate::format;
use crate::items::replace_rows;
use crate::setup_detail::input_item;
use crate::{Printer, SetupInputItem, SetupMeasurementItem};
use sailhand_core::Command;
use sailhand_core::domain::macro_runs::MacroRun;
use sailhand_core::domain::setup::rotation::{ROTATION_DECIMALS, measured_run};
use sailhand_core::domain::setup::{InputId, MEASURE_SPEEDS_MM_S, Measurement, StepDetail};
use slint::{ModelRc, VecModel};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

/// The key of the speed to measure with, the same for every gear.
pub const SPEED_KEY: &str = "measure_speed";
/// Before the id of a row: what is left to its mark.
const LEFT_KEY: &str = "left:";

/// The row a key of `Actions.setup-input` enters the rest of.
pub fn measurement_id(key: &str) -> Option<u32> {
    key.strip_prefix(LEFT_KEY)?.parse().ok()
}

/// Where the filament is marked, as the open step shows it.
pub fn mark_of(detail: &StepDetail) -> Option<f64> {
    detail.inputs.iter().find(|input| input.id == InputId::MarkAt)?.value
}

pub struct MeasureView {
    rows: Rc<VecModel<SetupMeasurementItem>>,
    /// The same instance at every refresh: a model counts as changed when it is another one.
    speeds: ModelRc<f32>,
    /// The gear each script was last sent for: the gears share the names of their commands.
    sent: RefCell<BTreeMap<String, String>>,
    /// The chosen gear while the helper Rotation distance is open.
    open_gear: RefCell<Option<String>>,
}

impl Default for MeasureView {
    fn default() -> Self {
        let speeds: Vec<f32> = MEASURE_SPEEDS_MM_S.iter().map(|speed| *speed as f32).collect();
        Self {
            rows: Rc::default(),
            speeds: ModelRc::new(VecModel::from(speeds)),
            sent: RefCell::default(),
            open_gear: RefCell::default(),
        }
    }
}

impl MeasureView {
    pub fn bind(&self, printer: &Printer) {
        printer.set_setup_measurements(ModelRc::from(self.rows.clone()));
    }

    /// The rows and the rotation distance of the open step; all empty for any other step.
    pub fn show(&self, printer: &Printer, detail: &StepDetail) {
        replace_rows(&self.rows, row_items(detail));
        let rotation = detail.rotation.as_ref();
        let used = rotation.and_then(|rotation| rotation.used);
        let new = rotation.and_then(|rotation| rotation.new);
        printer.set_setup_rotation_used(used.map_or_default(rotation_text).into());
        printer.set_setup_rotation_new(new.map_or_default(rotation_text).into());
    }

    /// The entry fields of the open step, and the speed where its gear offers a choice.
    pub fn input_items(&self, detail: &StepDetail) -> Vec<SetupInputItem> {
        let speed = detail.speed.map(|speed| SetupInputItem {
            key: SPEED_KEY.into(),
            label: "Speed".into(),
            value: speed as f32,
            unit: "mm/s".into(),
            choices: self.speeds.clone(),
            ..SetupInputItem::default()
        });
        detail.inputs.iter().map(input_item).chain(speed).collect()
    }

    pub fn open_gear(&self, gear: Option<&str>) {
        *self.open_gear.borrow_mut() = gear.map(str::to_owned);
    }

    /// This command is about to be sent for the gear `target`.
    pub fn sent(&self, command: &Command, target: &str) {
        if let Command::SetupScript { script, .. } = command {
            self.sent.borrow_mut().insert(script.clone(), target.to_owned());
        }
    }

    /// Whether the step shows this run: not one of another gear, and no measurement that went well, as its row is the
    /// result.
    pub fn shows_run(&self, run: &MacroRun) -> bool {
        let open = self.open_gear.borrow();
        let Some(open) = open.as_deref() else { return true };
        self.sent.borrow().get(&run.script).is_none_or(|gear| gear == open) && measured_run(run).is_none()
    }

    /// Another printer: its runs are others.
    pub fn forget(&self) {
        self.sent.borrow_mut().clear();
    }
}

/// A rotation distance with as many decimals as the core works them out.
pub fn rotation_text(value: f64) -> String {
    format!("{value:.ROTATION_DECIMALS$}")
}

fn row_items(detail: &StepDetail) -> Vec<SetupMeasurementItem> {
    let rows = (1..).zip(&detail.measurements);
    rows.map(|(number, row)| row_item(number, row, detail.standing_out.contains(&row.id))).collect()
}

fn row_item(number: i32, row: &Measurement, stands_out: bool) -> SetupMeasurementItem {
    let extruded = row.extruded().map_or_default(|mm| format!("{} extruded", format::path_distance(mm)));
    let encoder = row.encoder.map_or_default(|mm| format!("Encoder {}", format::path_distance(mm)));
    SetupMeasurementItem {
        number,
        id: i32::try_from(row.id).unwrap_or(i32::MAX),
        left: left_item(row),
        extruded: extruded.into(),
        encoder: encoder.into(),
        stands_out,
    }
}

fn left_item(row: &Measurement) -> SetupInputItem {
    SetupInputItem {
        key: format!("{LEFT_KEY}{}", row.id).into(),
        label: "Left to mark".into(),
        value: row.left.unwrap_or_default() as f32,
        shown: row.left.map_or_default(format::path_distance).into(),
        unit: "mm".into(),
        min: 0.0,
        max: row.mark as f32,
        decimals: 1,
        choices: ModelRc::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sailhand_core::domain::macro_runs::MacroRuns;
    use sailhand_core::domain::setup::{
        ActionId, HelperId, InputKey, SetupResults, StepId, StepInputs, catalog, find_action, step_detail,
    };
    use sailhand_core::sources::PrinterStatus;
    use sailhand_core::sources::klipper::{ExtruderConfig, KlippyState, Setup};
    use sailhand_core::sources::moonraker_server::gcode_store::{ConsoleKind, ConsoleLine};
    use slint::Model;

    const USED: f64 = 22.679;
    const ANSWER: &str = "// Extruder 'extruder' rotation distance set to 22.679000";

    /// The step Measure of one gear, as the app drives it.
    struct Bench {
        view: MeasureView,
        inputs: StepInputs,
        setup: Setup,
        status: PrinterStatus,
        target: &'static str,
    }

    impl Bench {
        fn extruder() -> Self {
            let extruder =
                |name: &str| ExtruderConfig { name: name.into(), rotation_distance: USED, max_extrude_only_mm: 500.0 };
            let setup = Setup { extruders: vec![extruder("extruder"), extruder("extruder1")], ..Setup::default() };
            let mut status = PrinterStatus { klippy_state: KlippyState::Ready, ..PrinterStatus::default() };
            status.extruder.can_extrude = true;
            status.motion.extrude_factor = 1.0;
            Self { view: MeasureView::default(), inputs: StepInputs::default(), setup, status, target: "extruder" }
        }

        fn enter(&mut self, input: InputId, value: f64) {
            let target = Some(self.target.to_owned());
            let key = InputKey { helper: HelperId::RotationDistance, step: StepId::Measure, target, input };
            self.inputs.numbers.insert(key, value);
        }

        fn detail(&self) -> StepDetail {
            let helpers = catalog(&self.setup, &self.status);
            let helper = helpers.iter().find(|helper| helper.id == HelperId::RotationDistance).unwrap();
            let step = helper.steps.iter().find(|step| step.id == StepId::Measure).unwrap();
            let results = SetupResults::default();
            step_detail(&self.setup, &self.status, helper, step, self.target, &self.inputs, &results)
        }

        /// Presses Extrude and returns the script that goes out.
        fn start(&mut self) -> String {
            let detail = self.detail();
            let action = find_action(&detail, ActionId::Extrude.key()).unwrap();
            self.view.sent(&action.command, self.target);
            self.inputs.rotation_sent(action, &detail, self.target, &self.status);
            let Command::SetupScript { script, .. } = &action.command else { panic!("no script") };
            script.clone()
        }

        fn end(&mut self, run: &MacroRun) {
            assert!(self.inputs.rotation_run_ended(run));
        }
    }

    fn finished(script: &str, error: Option<&str>) -> MacroRun {
        let mut runs = MacroRuns::default();
        runs.start(1, script, 0.0);
        runs.add_line(&ConsoleLine { kind: ConsoleKind::Response, message: ANSWER.into(), time: 1.0 });
        runs.finish(1, error.map(str::to_owned), 2.0, None);
        runs.last(script.split_whitespace().next().unwrap()).unwrap().clone()
    }

    fn done(script: &str) -> MacroRun {
        finished(script, None)
    }

    #[test]
    fn a_row_says_what_the_encoder_counted() {
        let row = |encoder| row_item(1, &Measurement { encoder, ..Measurement::default() }, false).encoder;
        assert_eq!(row(Some(449.8)), "Encoder 449.8 mm");
        assert_eq!(row(None), "");
    }

    #[test]
    fn a_row_says_what_was_left_and_what_went_through() {
        let mut bench = Bench::extruder();
        bench.enter(InputId::ExtrudeLength, 450.0);
        let script = bench.start();
        bench.end(&done(&script));
        let open = &row_items(&bench.detail())[0];
        assert_eq!((open.number, open.left.shown.as_str(), open.extruded.as_str()), (1, "", ""));
        assert_eq!((open.left.label.as_str(), open.left.unit.as_str()), ("Left to mark", "mm"));
        assert_eq!((open.left.min, open.left.max, open.left.decimals), (0.0, 470.0, 1));

        let id = measurement_id(&open.left.key).unwrap();
        bench.inputs.measurements.set_left(bench.target, id, 41.5);

        let row = &row_items(&bench.detail())[0];
        assert_eq!((row.left.key.as_str(), row.left.shown.as_str()), ("left:1", "41.5 mm"));
        assert_eq!((row.extruded.as_str(), row.encoder.as_str()), ("428.5 mm extruded", ""));
    }

    #[test]
    fn a_refresh_without_a_change_leaves_the_fields_as_they_are() {
        let mut bench = Bench::extruder();
        let script = bench.start();
        bench.end(&done(&script));

        let fields = bench.view.input_items(&bench.detail());

        assert_eq!(bench.view.input_items(&bench.detail()), fields);
        let keys: Vec<&str> = fields.iter().map(|field| field.key.as_str()).collect();
        assert_eq!(keys, ["mark_at", "extrude_length", "measure_speed"]);
        let speed = &fields[2];
        assert_eq!((speed.label.as_str(), speed.unit.as_str(), speed.value), ("Speed", "mm/s", 1.0));
        assert_eq!(speed.choices.iter().collect::<Vec<_>>(), [1.0, 3.0, 5.0, 10.0]);
        assert_eq!(fields[0].choices.row_count(), 0);
    }

    #[test]
    fn a_run_shows_only_at_its_gear() {
        let mut bench = Bench::extruder();
        bench.view.open_gear(Some("extruder"));
        let script = bench.start();
        let failed = finished(&script, Some("Move out of range"));
        assert!(bench.view.shows_run(&failed));
        assert!(!bench.view.shows_run(&done(&script)), "its row is the result");

        bench.view.open_gear(Some("extruder1"));
        assert!(!bench.view.shows_run(&failed));
        bench.end(&failed);
        bench.target = "extruder1";
        bench.status.extruder.active = Some("extruder1".into());
        let other = bench.start();
        assert!(bench.view.shows_run(&finished(&other, Some("Move out of range"))));

        bench.view.open_gear(None);
        assert!(bench.view.shows_run(&failed), "other helpers show their runs as before");
    }
}
