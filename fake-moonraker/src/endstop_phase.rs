//! `[endstop_phase stepper_z]` with a TMC driver on `stepper_z`, and `ENDSTOP_PHASE_CALIBRATE`. Source: Klipper
//! `klippy/extras/endstop_phase.py` at f7e0207 (read 2026-12-07), cited as "ep l.<n>". The module `endstop_phase`
//! (`EndstopPhases`, l.130-231) has a `get_status` and is listed; the section object `endstop_phase stepper_z` has none.
//! Only `stepper_z` has a driver, so only it keeps statistics (ep l.22-32 `lookup_tmc`, l.141-160); the other rails
//! are tracked without history and never reported. The trigger phases are made up (assumed).

use crate::gcode::CommandError;
use serde_json::{Map, Value, json};

pub const SECTION: &str = "endstop_phase stepper_z";
const STEPPER: &str = "stepper_z";
/// 16 microsteps (assumed) make `microsteps * 4` phases (ep l.60, the TMC reports the same).
const PHASES: usize = 64;
/// The phase of each homing in turn, repeating (assumed: a few steps of scatter around one value).
const TRIGGER_PHASES: [usize; 8] = [21, 22, 21, 20, 21, 21, 22, 21];
/// `mcu_position` of a homing: a multiple of the phases plus the phase (assumed; `phase = pos % phases`, ep l.36-50).
const MCU_POSITION_BASE: i64 = 6400;

/// What the module has seen since Klipper started.
#[derive(Debug, Clone, Default)]
pub struct EndstopPhases {
    /// Any rail was homed (`tracking` is not empty, ep l.211-214).
    tracking: bool,
    homings: usize,
    history: Vec<u32>,
    last: Option<(usize, i64)>,
}

impl EndstopPhases {
    /// A homing of the rails (`homing:home_rails_end`, ep l.141-169, 36-50); every homing of Z adds its phase.
    pub fn note_home(&mut self, z_homed: bool) {
        self.tracking = true;
        if !z_homed {
            return;
        }
        if self.history.is_empty() {
            self.history = vec![0; PHASES];
        }
        let phase = TRIGGER_PHASES[self.homings % TRIGGER_PHASES.len()];
        self.homings += 1;
        self.history[phase] += 1;
        self.last = Some((phase, MCU_POSITION_BASE + phase as i64));
    }

    /// `get_status` (ep l.220-228): the stepper with a history and its last homing.
    pub fn status(&self) -> Value {
        let mut last_home = Map::new();
        if !self.history.is_empty() {
            let (phase, position) = self.last.map_or((Value::Null, Value::Null), |(p, m)| (json!(p), json!(m)));
            last_home.insert(STEPPER.to_owned(), json!({ "phase": phase, "phases": PHASES, "mcu_position": position }));
        }
        json!({ "last_home": last_home })
    }

    /// `generate_stats` (ep l.191-208): the phase with the lowest summed distance of all trigger phases, and the range
    /// the homings covered around it.
    fn statistics(&self) -> (String, usize) {
        let history = &self.history;
        let doubled: Vec<u32> = history.iter().chain(history).copied().collect();
        let half = PHASES / 2;
        let mut costs: Vec<(usize, usize)> = (0..PHASES)
            .map(|i| {
                let phase = i + half;
                let cost = (i..i + PHASES).map(|j| doubled[j] as usize * j.abs_diff(phase)).sum();
                (cost, phase)
            })
            .collect();
        costs.sort_unstable();
        let best = costs[0].1;
        let found: Vec<usize> = (best - half..best + half).filter(|&j| doubled[j] > 0).collect();
        let best_phase = best % PHASES;
        let (low, high) = (found[0] % PHASES, found[found.len() - 1] % PHASES);
        (format!("// {STEPPER}: trigger_phase={best_phase}/{PHASES} (range {low} to {high})"), best_phase)
    }

    /// `ENDSTOP_PHASE_CALIBRATE [STEPPER=]` (ep l.171-190, 210-219). Without `STEPPER` it reports every stepper with a
    /// history (nothing at all if only rails without one were homed), or that nothing was homed. With one it needs a
    /// history (`Stats not available for stepper`) and leaves `trigger_phase` for `SAVE_CONFIG` (the section is
    /// replaced, ep l.185-188).
    pub fn calibrate(&self, stepper: Option<&str>) -> Result<Calibrated, CommandError> {
        let Some(stepper) = stepper else {
            let console = if !self.tracking {
                vec!["// No steppers found. (Be sure to home at least once.)".to_owned()]
            } else if self.history.is_empty() {
                Vec::new()
            } else {
                vec![self.statistics().0]
            };
            return Ok(Calibrated { console, pending: None });
        };
        if stepper != STEPPER || self.history.is_empty() {
            return Err(CommandError::new(format!("Stats not available for stepper {stepper}")));
        }
        let (line, phase) = self.statistics();
        let hint = "// The SAVE_CONFIG command will update the printer config\n// file with these parameters and restart the printer.";
        let trigger_phase = Map::from_iter([("trigger_phase".to_owned(), json!(format!("{phase}/{PHASES}")))]);
        Ok(Calibrated { console: vec![line, hint.to_owned()], pending: Some(trigger_phase) })
    }
}

#[derive(Debug, PartialEq)]
pub struct Calibrated {
    pub console: Vec<String>,
    /// The options for the section `SECTION`.
    pub pending: Option<Map<String, Value>>,
}

/// `stepper_z` and its driver as `configfile.settings` lists them (assumed values; the driver sets the phases).
pub fn config_sections() -> Map<String, Value> {
    Map::from_iter([
        ("stepper_z".to_owned(), json!({ "microsteps": 16, "position_endstop": 0.0, "position_min": 0.0 })),
        ("tmc2209 stepper_z".to_owned(), json!({ "uart_pin": "PC11", "run_current": 0.8 })),
        (SECTION.to_owned(), json!({ "endstop_align_zero": false })),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn homed_times(count: usize) -> EndstopPhases {
        let mut phases = EndstopPhases::default();
        for _ in 0..count {
            phases.note_home(true);
        }
        phases
    }

    #[test]
    fn nothing_is_found_before_a_homing_and_homing_other_rails_reports_nothing() {
        let phases = EndstopPhases::default();
        assert_eq!(phases.calibrate(None).unwrap().console, ["// No steppers found. (Be sure to home at least once.)"]);
        assert_eq!(phases.status()["last_home"], json!({}));
        let mut other = EndstopPhases::default();
        other.note_home(false);
        assert!(other.calibrate(None).unwrap().console.is_empty());
        assert_eq!(
            other.calibrate(Some("stepper_z")).unwrap_err().message(),
            "Stats not available for stepper stepper_z"
        );
    }

    #[test]
    fn every_homing_of_z_counts_and_the_report_gives_the_best_phase_and_range() {
        let phases = homed_times(8);
        assert_eq!(phases.calibrate(None).unwrap().console, ["// stepper_z: trigger_phase=21/64 (range 20 to 22)"]);
        assert_eq!(
            phases.status()["last_home"]["stepper_z"],
            json!({ "phase": 21, "phases": 64, "mcu_position": 6421 })
        );
    }

    #[test]
    fn with_a_stepper_the_phase_waits_for_save_config_and_other_steppers_have_no_stats() {
        let result = homed_times(3).calibrate(Some("stepper_z")).unwrap();
        assert_eq!(result.console[0], "// stepper_z: trigger_phase=21/64 (range 21 to 22)");
        assert!(result.console[1].starts_with("// The SAVE_CONFIG command will update the printer config\n// file"));
        assert_eq!(result.pending.unwrap()["trigger_phase"], "21/64");
        assert_eq!(
            homed_times(3).calibrate(Some("stepper_x")).unwrap_err().message(),
            "Stats not available for stepper stepper_x"
        );
    }
}
