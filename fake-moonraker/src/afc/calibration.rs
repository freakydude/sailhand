//! `CALIBRATE_AFC` and its prompts. Source: AFC-Klipper-Add-On at 790e74d; "fn" is `extras/AFC_functions.py`, "bt"
//! `extras/AFC_BoxTurtle.py`, "rs" `extras/AFC_respond.py`, "lg" `extras/AFC_logger.py`. An `info` or `raw` line reaches
//! the console without a prefix (lg L157-181), an error as `!! <msg>` while the command ends well (lg L250-280).
//! The measured lengths are assumed; `homing_enabled` is on as by default (`AFC.py` L276).

use super::*;
use crate::deferred::Deferred;
use crate::gcode::{AfcCalibrationRequest, Bound, float_param};

/// Simulated seconds of one calibration run and of the pause of `AFC_HAPPY_P` (fn L3226).
const CALIBRATION_SECONDS: f64 = 10.0;
const HAPPY_PRINTING_SECONDS: f64 = 3.0;
/// What a calibration of the lanes finds (assumed), in mm.
const MEASURED_DIST_HUB: [f64; 4] = [152.5, 83.25, 92.0, 147.5];
const MEASURED_BOWDEN: f64 = 1731.5;
const MEASURED_TD1: f64 = 1580.0;
/// `td1_bowden_length` of the hub, `afc_bowden_length - 50` by default (`AFC_hub.py` L58).
const TD1_BOWDEN_BEFORE: f64 = 1675.0;
/// `DISTANCE` of `CALIBRATE_AFC` in mm (fn L3033).
const DEFAULT_STEP: f64 = 25.0;
/// The one lane of the Box Turtle that names a TD-1 (`td1_device_id`, serial assumed).
pub(super) const TD1_LANE: &str = "lane1";
pub(super) const TD1_DEVICE_ID: &str = "E6614C30935D4C28";
/// `move_dis` of the hub, as `config_sections` states it.
pub(super) const HUB_MOVE_DIS: f64 = 75.0;
const PROMPT_END: &str = "// action:prompt_end";

type Button<'a> = (&'a str, String, &'a str);

/// The lines of a run and whether filament moved, which takes time.
#[derive(Default)]
struct Run {
    lines: Vec<String>,
    moved: bool,
    /// `FAKE_AFC_CALIBRATION_FAIL` asked for this run to fail.
    fails: bool,
}

impl Run {
    fn info(&mut self, message: impl Into<String>) {
        self.lines.push(message.into().trim_start().to_owned());
    }

    fn error(&mut self, message: &str) {
        self.lines.push(format!("{ERROR_PREFIX}{message}"));
    }

    /// `ConfigRewrite` for a key it finds in the configuration (fn L364-365).
    fn saved(&mut self, message: &str, key: &str, value: f64, section: &str) {
        self.info(format!(
            "{message}\n<span class=info--text>Saved {key}:{value:?} in {section} section to configuration file</span>"
        ));
    }

    /// `create_custom_p` (rs L60-86): begin, text, buttons, the Cancel footer, show.
    fn prompt(&mut self, title: &str, text: &str, buttons: &[Button<'_>], cancel: bool) {
        self.lines.push(format!("// action:prompt_begin {title}"));
        self.lines.extend(text.split('\n').map(|line| format!("// action:prompt_text {line}")));
        self.lines.extend(
            buttons.iter().map(|(label, command, style)| format!("// action:prompt_button {label}|{command}|{style}")),
        );
        if cancel {
            self.lines.push(
                "// action:prompt_footer_button Cancel|RESPOND TYPE=command MSG=action:prompt_end|warning".to_owned(),
            );
        }
        self.lines.push("// action:prompt_show".to_owned());
    }

    /// `_afc_cali_comp` (fn L1186-1210).
    fn completed(&mut self, lanes: &[String], title: &str) {
        let mut text = String::new();
        if !lanes.is_empty() {
            text = format!("Calibration was completed for {}.", lanes.join(", "));
        }
        text.push_str("\nWould you like to do more calibrations?");
        let buttons = [
            ("Yes", "AFC_Calibration".to_owned(), "primary"),
            ("No", "AFC_HAPPY_P STEP='AFC Calibration'".to_owned(), "info"),
        ];
        self.prompt(title, &text, &buttons, true);
    }

    /// `_afc_cali_fail` (fn L1214-1250); `distance` as AFC prints it.
    fn failed(&mut self, lane: &str, distance: Option<String>, reset_lane: bool, title: &str, message: &str) {
        let mut text = format!("{title} for {lane}. ");
        let mut buttons = Vec::new();
        if reset_lane {
            text.push_str(
                "First: reset lane, Second: review messages and take necessary action and re-run calibration.",
            );
            let distance = distance.map(|distance| format!(" DISTANCE={distance}")).unwrap_or_default();
            buttons.push(("Reset lane", format!("AFC_LANE_RESET LANE={lane}{distance}"), "primary"));
        }
        if !message.is_empty() {
            text.push_str(&format!("\nFail message: {message}"));
        }
        self.prompt(title, &text, &buttons, true);
    }
}

impl Afc {
    pub(super) fn has_td1(&self) -> bool {
        self.layout == AfcLayout::BoxTurtle
    }

    pub fn take_deferred(&mut self) -> Deferred {
        std::mem::take(&mut self.deferred)
    }

    /// The lengths AFC wrote into its configuration survive a restart.
    pub fn keep_saved_values(&mut self, before: &Self) {
        for (lane, old) in self.lanes.iter_mut().zip(&before.lanes) {
            lane.dist_hub = old.dist_hub;
        }
        self.bowden_length = before.bowden_length;
        self.unload_bowden_length = before.unload_bowden_length;
    }

    pub(super) fn fake_calibration_fail(&mut self) {
        self.calibration_fails = true;
    }

    /// `cmd_AFC_HAPPY_P` (fn L3205-3227).
    pub(super) fn happy_printing(&mut self, step: Option<&str>) {
        let mut run = Run::default();
        run.prompt(&format!("{} Completed", step.unwrap_or("None")), "Happy Printing!", &[], false);
        self.console.extend(run.lines);
        self.deferred.add(HAPPY_PRINTING_SECONDS, [PROMPT_END.to_owned()]);
    }

    /// `cmd_CALIBRATE_AFC` (fn L2995-3203).
    pub(super) fn calibrate(&mut self, request: &AfcCalibrationRequest) -> Result<(), CommandError> {
        let step = match &request.distance {
            Some(text) => float_param(&request.line, "DISTANCE", text, Bound::None)?,
            None => DEFAULT_STEP,
        };
        self.console.push(PROMPT_END.to_owned());
        let mut run = Run::default();
        if self.refuses(&mut run, request) {
            self.console.extend(run.lines);
            return Ok(());
        }
        let td1 = self.td1_lane(&mut run, request.td1.as_deref());
        run.fails = std::mem::take(&mut self.calibration_fails);
        self.run_calibration(&mut run, request, td1, step);
        if run.moved {
            self.deferred.add(CALIBRATION_SECONDS, run.lines);
        } else {
            self.console.extend(run.lines);
        }
        Ok(())
    }

    /// The checks before anything moves (fn L3040-3062).
    fn refuses(&self, run: &mut Run, request: &AfcCalibrationRequest) -> bool {
        if let Some(current) = self.current() {
            run.info(format!("current afc {} is not None, cannot calibrate", self.lanes[current].name));
            run.error("Tool must be unloaded to calibrate system");
            return true;
        }
        let unknown = |name: &&str| self.lane_index(name).is_none();
        let lane = request.lane.as_deref().filter(|lane| *lane != "all");
        let message = if let Some(lane) = lane.filter(unknown) {
            format!("'{lane}' is not a valid lane")
        } else if let Some(unit) = request.unit.as_deref().filter(|unit| *unit != self.unit().1) {
            format!("'{unit}' is not a valid unit")
        } else if let Some(lane) = request.bowden.as_deref().filter(unknown) {
            format!("'{lane}' is not a valid lane to calibrate bowden length")
        } else {
            return false;
        };
        run.error(&message);
        true
    }

    /// The lane to calibrate to the TD-1, if the request names a valid one (fn L3064-3076).
    fn td1_lane(&self, run: &mut Run, name: Option<&str>) -> Option<usize> {
        let name = name?;
        if !self.has_td1() {
            run.error("TD-1 is not present, will not be able to calibrate bowden length for TD-1");
            return None;
        }
        let lane = self.lane_index(name);
        if lane.is_none() {
            run.error(&format!("'{name}' is not a valid lane to calibrate TD-1 bowden length"));
        }
        lane
    }

    fn run_calibration(&mut self, run: &mut Run, request: &AfcCalibrationRequest, td1: Option<usize>, step: f64) {
        let mut calibrated = Vec::new();
        let mut checked = false;
        let mut title = "AFC Calibration";
        match request.lane.as_deref() {
            Some(lanes) => {
                if !self.calibrate_lanes(run, lanes, &mut calibrated) {
                    return;
                }
                checked = true;
            }
            None => run.info("No lanes selected to calibrate dist_hub"),
        }
        if let Some(index) = request.bowden.as_deref().and_then(|name| self.lane_index(name)) {
            run.info("Starting AFC distance Calibrations");
            if !self.calibrate_bowden(run, index) {
                return;
            }
            checked = true;
            calibrated.push(format!("Bowden_length: {}", self.lanes[index].name));
            run.info("Bowden length calibration Done!");
        }
        if let Some(index) = td1 {
            title = "TD-1 Calibration";
            if !self.calibrate_td1(run, index, step) {
                return;
            }
            checked = true;
            calibrated.push(format!("'TD1_Bowden_length: {}'", self.lanes[index].name));
        }
        if checked {
            run.completed(&calibrated, title);
        }
    }

    /// `_lane_calibration` (fn L1090-1180); `false` once a lane failed. An empty lane is only skipped.
    fn calibrate_lanes(&mut self, run: &mut Run, lanes: &str, calibrated: &mut Vec<String>) -> bool {
        run.info("Starting AFC distance Calibrations");
        let indexes = match self.lane_index(lanes) {
            Some(index) => vec![index],
            None => (0..self.lanes.len()).collect(),
        };
        for index in indexes {
            let name = self.lanes[index].name.clone();
            if !self.lanes[index].loaded {
                run.info(format!("{name} not loaded skipping to next loaded lane"));
                continue;
            }
            let done = if self.lanes[index].hub == DIRECT_HUB {
                self.calibrate_bowden(run, index)
            } else {
                self.calibrate_dist_hub(run, index)
            };
            if !done {
                return false;
            }
            calibrated.push(name);
        }
        run.info("Lane calibration Done!");
        true
    }

    /// `calibrate_lane` (bt L555-634) with its failure prompt (fn L1140-1160).
    fn calibrate_dist_hub(&mut self, run: &mut Run, index: usize) -> bool {
        let name = self.lanes[index].name.clone();
        if self.hub_state() {
            let message = "Hub is not clear, check before calibration";
            run.error(message);
            run.failed(&name, Some("0".to_owned()), false, "AFC Calibration Failed", message);
            return false;
        }
        run.moved = true;
        run.info(format!("Calibrating {name}"));
        if std::mem::take(&mut run.fails) {
            let distance = self.lanes[index].dist_hub + 100.0;
            let message = format!(
                "\nFailed to calibrate dist_hub for {name} after moving {distance:?}mm. If filament stopped short of \
                 the hub during calibration use the following command to increase dist_hub value SET_HUB_DIST \
                 LANE={name} LENGTH=+(distance the filament was short from the hub)"
            );
            self.lanes[index].past_hub = true;
            run.error(&message);
            run.failed(&name, Some(format!("{distance:?}")), true, "AFC Calibration Failed", &message);
            return false;
        }
        let old = self.lanes[index].dist_hub;
        let new = MEASURED_DIST_HUB[index % MEASURED_DIST_HUB.len()];
        self.lanes[index].dist_hub = new;
        self.lanes[index].loaded_to_hub = true;
        let message = format!("\n{name} dist_hub: New: {new:?} Old: {old:?}");
        run.saved(&message, "dist_hub", new, &format!("AFC_stepper {name}"));
        true
    }

    /// `calibrate_bowden` (bt L160-342) with its failure prompt (fn L3128-3143).
    fn calibrate_bowden(&mut self, run: &mut Run, index: usize) -> bool {
        let name = self.lanes[index].name.clone();
        let direct = self.lanes[index].hub == DIRECT_HUB;
        run.moved = true;
        run.info(if direct {
            format!("Calibrating dist_hub Length for {name}")
        } else {
            format!("Calibrating Bowden Length with {name}")
        });
        let old = if direct { self.lanes[index].dist_hub } else { self.bowden_length };
        let failure = if !self.lanes[index].loaded {
            let distance = self.lanes[index].dist_hub + 200.0;
            Some((format!("Failed Moving to hub after {distance:?}mm"), distance))
        } else if std::mem::take(&mut run.fails) {
            let distance = old + 500.0;
            let advice = if direct {
                format!("SET_HUB_DIST LANE={name}")
            } else {
                format!("SET_BOWDEN_LENGTH HUB={BOX_TURTLE_UNIT}")
            };
            self.lanes[index].past_hub = !direct;
            let message = format!(
                "while moving to toolhead. Failed after {distance:?}mm, if filament stopped short of the toolhead \
                 sensor/ramming during calibrationuse the following command to increase bowden length\n {advice} \
                 LENGTH=+(distance the filament was short from the toolhead)"
            );
            Some((message, distance))
        } else {
            None
        };
        if let Some((why, distance)) = failure {
            let message = format!("{name} failed to calibrate bowden length {why}");
            run.error(&message);
            let reset_lane = !direct && self.hub_state();
            run.failed(&name, Some(format!("{distance:?}")), reset_lane, "AFC Bowden Calibration Failed", &message);
            return false;
        }
        if direct {
            self.lanes[index].dist_hub = MEASURED_BOWDEN;
            let message = format!("\n dist_hub: New: {MEASURED_BOWDEN:?} Old: {old:?}");
            run.saved(&message, "dist_hub", MEASURED_BOWDEN, &format!("AFC_lane {name}"));
            return true;
        }
        let section = format!("AFC_hub {BOX_TURTLE_UNIT}");
        let old_unload = self.unload_bowden_length;
        self.bowden_length = MEASURED_BOWDEN;
        self.unload_bowden_length = MEASURED_BOWDEN;
        self.lanes[index].loaded_to_hub = true;
        let message = format!("\n afc_bowden_length: New: {MEASURED_BOWDEN:?} Old: {old:?}");
        run.saved(&message, "afc_bowden_length", MEASURED_BOWDEN, &section);
        let message = format!("\n afc_unload_bowden_length: New: {MEASURED_BOWDEN:?} Old: {old_unload:?}");
        run.saved(&message, "afc_unload_bowden_length", MEASURED_BOWDEN, &section);
        true
    }

    /// The TD-1 part of `cmd_CALIBRATE_AFC` (fn L3160-3196) and `calibrate_td1` (bt L344-449).
    fn calibrate_td1(&mut self, run: &mut Run, index: usize, step: f64) -> bool {
        const TITLE: &str = "TD-1 Calibration Failed";
        let name = self.lanes[index].name.clone();
        if self.hub_state() {
            let message = format!(
                "{BOX_TURTLE_UNIT} hub is triggered, make sure hub is clear before trying to calibrate TD-1 bowden \
                 length"
            );
            run.error(&message);
            run.failed(&name, Some("0".to_owned()), false, TITLE, &message);
            return false;
        }
        let failure = if name != TD1_LANE {
            let why = format!(
                "Cannot calibrate TD-1 for {name}, td1_device_id is a required field in AFC_hub or per AFC_lane"
            );
            Some((why, "0".to_owned()))
        } else {
            run.moved = true;
            run.info(format!("Calibrating bowden length to TD-1 device with {name}"));
            if !self.lanes[index].loaded {
                let distance = self.lanes[index].dist_hub + HUB_MOVE_DIS + 200.0;
                Some((format!("Failed Moving to hub after {distance:?}mm"), format!("{distance:?}")))
            } else if std::mem::take(&mut run.fails) {
                // The first step past the bowden length (bt L395-401).
                let step = step.max(1.0);
                let distance = ((self.bowden_length / step).floor() + 1.0) * step;
                self.lanes[index].past_hub = true;
                let why = format!("TD-1 failed to detect filament after moving {distance:?}mm");
                Some((why, format!("{distance:?}")))
            } else {
                None
            }
        };
        if let Some((why, distance)) = failure {
            let message = format!("{name} failed to calibrate TD-1 bowden length, {why}");
            run.error(&message);
            run.failed(&name, Some(distance), true, TITLE, &message);
            return false;
        }
        let step = step.max(1.0);
        let new = (MEASURED_TD1 / step).ceil() * step;
        let message = format!("\n td1_bowden_length: New: {new:?} Old: {TD1_BOWDEN_BEFORE:?}");
        run.saved(&message, "td1_bowden_length", new, &format!("AFC_hub {BOX_TURTLE_UNIT}"));
        true
    }
}
