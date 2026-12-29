//! Klipper's calibration helpers, simplified: `manual_probe` (`PROBE_CALIBRATE`, `MANUAL_PROBE`, `TESTZ`), the paper
//! test of `bed_screws`, `SCREWS_TILT_CALCULATE` with fixed results, the bed mesh with its profiles and what
//! `SAVE_CONFIG` would write (`configfile.save_config_pending_items`). Behaviour follows
//! `klippy/extras/manual_probe.py`, `bed_screws.py`, `bed_mesh.py` and `configfile.py` (read 2026-10-28 and
//! 2026-10-29); measured values are made up.

use crate::axis_twist::{self, Compensation};
use crate::bed_mesh::{MeshGrid, MeshPoints};
use crate::eddy_drift::{self, DriftProbe, Outcome};
use crate::eddy_probe::{self, EddyProbe, TapStep};
use crate::gcode::CommandError;
use crate::hardware_check::ProbeKind;
use crate::numbers::round;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

/// `x_offset` and `y_offset` of the simulated `[probe]` (assumed).
const PROBE_OFFSET: [f64; 2] = [23.0, -22.5];
/// Which kind of probe section the machine has; it names the section `PROBE_CALIBRATE` writes to.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ProbeVariant {
    /// `[probe]`.
    #[default]
    Switch,
    /// `[bltouch]` (`bltouch.py` l.305 `add_object('probe')`, the section's name is the object's `name`).
    BlTouch,
    /// `[load_cell_probe]`, a nozzle probe without offsets.
    LoadCell,
}

impl ProbeVariant {
    pub fn section(self) -> &'static str {
        match self {
            Self::Switch => "probe",
            Self::BlTouch => "bltouch",
            Self::LoadCell => crate::load_cell::SECTION,
        }
    }

    fn offsets(self) -> [f64; 2] {
        if self == Self::LoadCell { [0.0, 0.0] } else { PROBE_OFFSET }
    }
}

/// Largest step of a bisecting `TESTZ`, as in `manual_probe.py`.
const BISECT_MAX: f64 = 0.2;
/// What Klipper prints after `configfile.set` (probe.py l.100-103, pe l.309-313).
const SAVE_CONFIG_HINT_RESTART: &str =
    "The SAVE_CONFIG command will update the printer config file\nwith the above and restart the printer.";
/// What the Eddy probe prints after saving its table (pe l.119-121).
const SAVE_CONFIG_HINT_EDDY: &str =
    "The SAVE_CONFIG command will update the printer config file\nand restart the printer.";
/// Height the nozzle waits at when a manual probe starts.
const START_HEIGHT: f64 = 2.0;
/// The configured `z_offset` of the simulated probe.
pub const PROBE_Z_OFFSET: f64 = 1.0;
/// The bed screws of a bed slinger (names and positions of a Sidewinder X2).
pub const SCREWS: [(&str, [f64; 2]); 4] = [
    ("back left", [27.0, 272.5]),
    ("front left", [27.0, 72.5]),
    ("front right", [227.0, 72.5]),
    ("back right", [227.0, 272.5]),
];
/// `SCREWS_TILT_CALCULATE` results per screw: sign and turns; the first screw is the base.
const SCREW_TILT: [(&str, f64); 4] = [("CW", 0.0), ("CW", 18.0), ("CCW", 65.0), ("CW", 2.0)];
/// What is left of each deviation after the person turned the screws once (assumed: the person turned the screws as
/// told; a quarter, so that every screw is under `00:06` after the third run).
const SCREW_RESIDUE: f64 = 0.25;
/// Minutes of `SCREW_TILT` per turn (`screws_tilt_adjust.py` l.114-115: `minutes = round(decimal_part * 60)`).
const MINUTES_PER_TURN: f64 = 60.0;
/// The id in the name of an adaptive mesh, `adaptive-%X` of `id(self)` (`bed_mesh.py` l.1323); made up.
const ADAPTIVE_ID_BASE: u64 = 0x7F3A_2C10_9D50;
const DEFAULT_MESH: &str = "default";
/// Profiles saved before the start, each with its own tilt of the made-up surface.
const SAVED_MESHES: [(&str, f64); 2] = [(DEFAULT_MESH, 0.0), ("pei-textured", 0.03)];

#[derive(Debug, Clone, PartialEq)]
pub enum CalibrationCommand {
    ProbeCalibrate,
    /// `Z_ENDSTOP_CALIBRATE` and `Z_OFFSET_APPLY_ENDSTOP`: only with a Z endstop (`manual_probe.py` l.60-75).
    ZEndstopCalibrate,
    ZOffsetApplyEndstop,
    EddyDriveCurrent {
        chip: String,
    },
    /// `method` is `MANUAL_METHOD`: absent or `manual` for the paper test, `tap` for the tap probe.
    EddyCalibrate {
        chip: String,
        method: Option<String>,
    },
    /// `TEMPERATURE_PROBE_CALIBRATE`: the arguments stay text, as Klipper checks them one by one (tp l.334-366).
    DriftCalibrate {
        line: String,
        probe: Option<String>,
        target: Option<String>,
        step: Option<String>,
    },
    /// `TEMPERATURE_PROBE_NEXT` and `_COMPLETE` exist only while a drift calibration runs (tp l.369-377, l.252-254).
    DriftNext,
    DriftComplete,
    EddyTap(TapStep),
    /// `Z_OFFSET_APPLY_PROBE`; `tap` is `METHOD=tap` (only the Eddy probe looks at it).
    ZOffsetApplyProbe {
        tap: bool,
    },
    ManualProbe,
    TestZ(TestZ),
    Accept,
    Adjusted,
    Abort,
    BedScrewsAdjust,
    ScrewsTiltCalculate,
    BedMeshCalibrate {
        profile: Option<String>,
        probe_count: Option<(usize, usize)>,
        round_probe_count: Option<usize>,
        /// `ADAPTIVE=1` (`bed_mesh.py` l.454).
        adaptive: bool,
    },
    /// `AXIS_TWIST_COMPENSATION_CALIBRATE AXIS= SAMPLE_COUNT=` (`axis_twist_compensation.py` l.158-162).
    AxisTwistCalibrate {
        axis: String,
        sample_count: i64,
    },
    BedMeshLoad {
        profile: String,
    },
    BedMeshClear,
    BedMeshSave {
        profile: String,
    },
    BedMeshRemove {
        profile: String,
    },
}

/// `TESTZ Z=`: a relative move, `+`/`-` halfway to the nearest height tried, `++`/`--` all the way.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TestZ {
    By(f64),
    Up { half: bool },
    Down { half: bool },
}

impl TestZ {
    pub fn parse(value: &str) -> Result<Self, CommandError> {
        match value {
            "+" => Ok(Self::Up { half: true }),
            "++" => Ok(Self::Up { half: false }),
            "-" => Ok(Self::Down { half: true }),
            "--" => Ok(Self::Down { half: false }),
            number => number
                .parse()
                .map(Self::By)
                .map_err(|_| CommandError::new(format!("Unable to parse '{number}' as a float"))),
        }
    }
}

/// Where a Z endstop keeps its height.
const Z_STEPPER_SECTION: &str = "stepper_z";
const POSITION_ENDSTOP: &str = "position_endstop";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProbePurpose {
    /// `PROBE_CALIBRATE`: on `ACCEPT` the probe's `z_offset` becomes pending.
    ProbeOffset,
    /// `Z_ENDSTOP_CALIBRATE`: on `ACCEPT` `position_endstop` of `[stepper_z]` becomes pending.
    EndstopPosition,
    /// `PROBE_EDDY_CURRENT_CALIBRATE`: on `ACCEPT` the measurement of the Z heights follows and the `calibrate` table
    /// becomes pending (pe l.118-132; Klipper takes minutes, here it is instant).
    EddyHeights,
    /// A sample of the drift calibration (tp l.208-237, l.406-426).
    DriftSample,
    /// `MANUAL_PROBE`: the height is only reported.
    Height,
    /// A point of `AXIS_TWIST_COMPENSATION_CALIBRATE`.
    AxisTwist,
}

#[derive(Debug, Clone, PartialEq)]
struct ManualProbe {
    purpose: ProbePurpose,
    z: f64,
    tried: Vec<f64>,
}

impl ManualProbe {
    fn new(purpose: ProbePurpose) -> Self {
        Self { purpose, z: START_HEIGHT, tried: Vec::new() }
    }

    /// Like `cmd_TESTZ`: remember the current height, then move.
    fn test(&mut self, step: TestZ) {
        let z = self.z;
        if !self.tried.contains(&z) {
            self.tried.push(z);
            self.tried.sort_by(f64::total_cmp);
        }
        self.z = match step {
            TestZ::By(distance) => z + distance,
            TestZ::Up { half } => {
                let above = self.above(z).unwrap_or(f64::MAX);
                (if half { f64::midpoint(above, z) } else { above }).min(z + BISECT_MAX)
            }
            TestZ::Down { half } => {
                let below = self.below(z).unwrap_or(f64::MIN);
                (if half { f64::midpoint(below, z) } else { below }).max(z - BISECT_MAX)
            }
        };
    }

    fn above(&self, z: f64) -> Option<f64> {
        self.tried.iter().copied().find(|tried| *tried > z)
    }

    fn below(&self, z: f64) -> Option<f64> {
        self.tried.iter().copied().rev().find(|tried| *tried < z)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct BedScrews {
    current: usize,
    accepted: i64,
}

/// What `exclude_object` knows when `BED_MESH_CALIBRATE ADAPTIVE=1` asks (`bed_mesh.py` l.456-461).
#[derive(Debug, Clone, Default, PartialEq)]
pub enum ExcludeObjects {
    /// No `[exclude_object]` section.
    #[default]
    Disabled,
    /// The polygon points of the objects defined by the file, one entry per object; empty without definitions.
    Defined { objects: usize, points: Vec<[f64; 2]> },
    /// Objects without `POLYGON`: Klipper's `obj["polygon"]` raises a `KeyError` (l.469).
    WithoutPolygon,
}

/// What the simulated printer has and where its helpers stand.
/// A measured mesh: its grid and the heights.
#[derive(Debug, Clone, PartialEq)]
struct Mesh {
    grid: MeshGrid,
    points: MeshPoints,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Calibration {
    probe: bool,
    /// The probe is an Eddy current probe: Klipper registers no `PROBE_CALIBRATE` for it (pe l.1055,
    /// `can_set_z_offset=False`; probe.py l.56-60).
    eddy: Option<EddyProbe>,
    /// `[temperature_probe eddy]`, which comes with the Eddy probe (same name, tp l.121-135).
    drift: Option<DriftProbe>,
    /// The `z_offset` of `[probe]` as the file holds it (`SAVE_CONFIG` changes it).
    probe_z_offset: f64,
    /// `position_endstop` of `[stepper_z]` as the file holds it; `None` where the probe homes Z.
    position_endstop: Option<f64>,
    variant: ProbeVariant,
    bed_mesh: bool,
    screws: bool,
    manual_probe: Option<ManualProbe>,
    /// `[axis_twist_compensation]` is configured (X axis).
    axis_twist: bool,
    twist_run: Option<axis_twist::Run>,
    /// What `SAVE_CONFIG` wrote into the section.
    twist_saved: Option<Compensation>,
    /// The result waiting for `SAVE_CONFIG`.
    twist_saved_pending: Option<Compensation>,
    exclude_objects: ExcludeObjects,
    adaptive_runs: u64,
    /// `SCREWS_TILT_CALCULATE` runs so far; each shows smaller adjustments.
    screw_runs: i32,
    /// Console lines written since the last call.
    console: Vec<String>,
    bed_screws: Option<BedScrews>,
    screw_results: bool,
    /// Name and points; like Klipper, the active mesh stays when its profile is removed.
    active_mesh: Option<(String, Mesh)>,
    meshes: BTreeMap<String, Mesh>,
    /// The mesh of `[bed_mesh]` (and what `BED_MESH_CALIBRATE` starts from).
    mesh_config: Option<MeshGrid>,
    /// `None` for a section `SAVE_CONFIG` removes.
    pending: BTreeMap<String, Option<Map<String, Value>>>,
}

impl Calibration {
    /// `screws` adds both `[bed_screws]` and `[screws_tilt_adjust]`; a bed mesh starts with saved profiles.
    pub fn new(probe: bool, eddy: bool, bed_mesh: bool, screws: bool) -> Self {
        let mut calibration = Self {
            probe,
            eddy: eddy.then(EddyProbe::default),
            drift: eddy.then(DriftProbe::default),
            probe_z_offset: PROBE_Z_OFFSET,
            bed_mesh,
            screws,
            ..Self::default()
        };
        calibration.configure_mesh(false);
        calibration
    }

    /// `[axis_twist_compensation]` with `calibrate_start_x`, `calibrate_end_x` and `calibrate_y`.
    pub fn with_axis_twist(mut self) -> Self {
        self.axis_twist = self.probe;
        self
    }

    /// `[bltouch]` or `[load_cell_probe]` instead of `[probe]`.
    pub fn with_probe_variant(mut self, variant: ProbeVariant) -> Self {
        self.variant = variant;
        self
    }

    /// A Z endstop of its own at height 0 (made up).
    pub fn with_z_endstop(mut self) -> Self {
        self.position_endstop = Some(0.0);
        self
    }

    pub fn position_endstop(&self) -> Option<f64> {
        self.position_endstop
    }

    /// What `exclude_object` holds right now; the printer sets it before every command.
    pub fn set_exclude_objects(&mut self, exclude_objects: ExcludeObjects) {
        self.exclude_objects = exclude_objects;
    }

    /// The console lines the helpers wrote since the last call.
    pub fn take_console(&mut self) -> Vec<String> {
        std::mem::take(&mut self.console)
    }

    /// Which probe the commands `QUERY_PROBE`, `PROBE` and `PROBE_ACCURACY` talk to, if the machine has one.
    /// The `z_offset` of `[probe]` (a nozzle probe like the Eddy or load cell one has none in the fake).
    pub fn switch_probe_z_offset(&self) -> f64 {
        self.probe_z_offset
    }

    pub fn probe_kind(&self) -> Option<ProbeKind> {
        if !self.probe {
            return None;
        }
        Some(match &self.eddy {
            Some(eddy) => ProbeKind::Eddy {
                x_offset: eddy_probe::OFFSET[0],
                y_offset: eddy_probe::OFFSET[1],
                calibrated: eddy.is_calibrated(),
            },
            None => {
                let [x_offset, y_offset] = self.variant.offsets();
                ProbeKind::Switch { x_offset, y_offset }
            }
        })
    }

    /// Probing, and so homing Z on the Eddy probe, needs the `calibrate` table (pe l.55-58 `verify_calibrated`).
    pub fn check_eddy_can_probe(&self) -> Result<(), CommandError> {
        match &self.eddy {
            Some(eddy) if !eddy.is_calibrated() => Err(CommandError::new("Must calibrate probe_eddy_current first")),
            _ => Ok(()),
        }
    }

    pub fn has_probe(&self) -> bool {
        self.probe
    }

    /// The Eddy probe was never set up: no `calibrate` table, no `reg_drive_current` (`--eddy-fresh`). Apply before
    /// `with_eddy_tap`.
    pub fn with_eddy_fresh(mut self) -> Self {
        self.eddy = self.eddy.map(|_| EddyProbe::fresh());
        self
    }

    /// `tap_threshold` is configured in the Eddy section from the start (`--eddy-tap`).
    pub fn with_eddy_tap(mut self) -> Self {
        self.eddy = self.eddy.map(EddyProbe::with_tap_threshold);
        self
    }

    /// A round bed: `[bed_mesh]` has `mesh_radius` instead of `mesh_min`/`mesh_max`, and the saved profiles follow.
    pub fn with_round_mesh(mut self) -> Self {
        self.configure_mesh(true);
        self
    }

    fn configure_mesh(&mut self, round: bool) {
        if !self.bed_mesh {
            return;
        }
        let grid = MeshGrid::configured(round);
        self.mesh_config = Some(grid);
        self.meshes = SAVED_MESHES
            .iter()
            .map(|(name, tilt)| ((*name).to_owned(), Mesh { grid, points: grid.heights(*tilt) }))
            .collect();
    }

    /// `homed`: whether all axes are homed; Klipper refuses to probe or move to a screw otherwise.
    pub fn apply(&mut self, command: CalibrationCommand, homed: bool) -> Result<(), CommandError> {
        match command {
            CalibrationCommand::ProbeCalibrate if self.probe && self.eddy.is_none() => {
                self.start_probe(ProbePurpose::ProbeOffset, homed)?
            }
            CalibrationCommand::ZEndstopCalibrate if self.position_endstop.is_some() => {
                self.start_probe(ProbePurpose::EndstopPosition, homed)?
            }
            CalibrationCommand::EddyDriveCurrent { chip } if self.eddy.is_some() => {
                EddyProbe::check_chip(&chip)?;
                self.set_eddy_pending(EddyProbe::measure_drive_current());
            }
            CalibrationCommand::EddyCalibrate { chip, method } if self.eddy.is_some() => {
                EddyProbe::check_chip(&chip)?;
                self.calibrate_eddy_heights(method.as_deref(), homed)?
            }
            CalibrationCommand::DriftCalibrate { line, probe, target, step } if self.drift.is_some() => {
                self.start_drift(&line, probe.as_deref(), target.as_deref(), step.as_deref(), homed)?
            }
            CalibrationCommand::DriftNext if self.drift_running() => {
                self.verify_no_manual_probe()?;
                if let Some(drift) = self.drift.as_mut() {
                    drift.note_next_sample();
                }
                self.manual_probe = Some(ManualProbe::new(ProbePurpose::DriftSample));
            }
            CalibrationCommand::DriftComplete if self.drift_running() => {
                self.verify_no_manual_probe()?;
                let outcome = self.drift.as_mut().map_or_default(DriftProbe::complete);
                self.apply_drift_outcome(outcome);
            }
            CalibrationCommand::EddyTap(step) if self.eddy.is_some() => {
                let measured = self.eddy.as_mut().map(|eddy| eddy.tap(step)).transpose()?.flatten();
                if let Some(option) = measured {
                    self.set_eddy_pending(option);
                }
            }
            CalibrationCommand::ManualProbe => self.start_probe(ProbePurpose::Height, homed)?,
            CalibrationCommand::TestZ(step) => self.probing()?.test(step),
            CalibrationCommand::Accept if self.manual_probe.is_some() => self.accept_probe(),
            CalibrationCommand::Accept | CalibrationCommand::Adjusted if self.bed_screws.is_some() => {
                self.accept_screw(command == CalibrationCommand::Adjusted)
            }
            CalibrationCommand::Abort
                if self.manual_probe.is_some() || self.bed_screws.is_some() || self.drift_running() =>
            {
                let aborted = self.manual_probe.take();
                self.bed_screws = None;
                // The paper test of a sample or the wait between two samples: ABORT ends the calibration (tp l.433-434).
                if self.drift_running()
                    && aborted.as_ref().is_none_or(|probe| probe.purpose == ProbePurpose::DriftSample)
                {
                    let outcome = self.drift.as_mut().map_or_default(DriftProbe::abort);
                    self.apply_drift_outcome(outcome);
                }
                if self.twist_run.take().is_some() {
                    self.console.push(axis_twist::Run::cancelled_line());
                }
            }
            CalibrationCommand::AxisTwistCalibrate { axis, sample_count } if self.axis_twist => {
                self.start_axis_twist(&axis, sample_count, homed)?
            }
            CalibrationCommand::BedScrewsAdjust if self.screws => {
                if self.is_waiting() {
                    return Err(CommandError::new("Already in bed_screws helper; use ABORT to exit"));
                }
                must_be_homed(homed)?;
                self.bed_screws = Some(BedScrews { current: 0, accepted: 0 });
            }
            CalibrationCommand::ScrewsTiltCalculate if self.screws && self.probe => {
                must_be_homed(homed)?;
                if self.screw_results {
                    self.screw_runs += 1;
                }
                self.screw_results = true;
            }
            CalibrationCommand::BedMeshCalibrate { profile, probe_count, round_probe_count, adaptive }
                if self.bed_mesh && self.probe =>
            {
                must_be_homed(homed)?;
                let profile = profile.unwrap_or_else(|| DEFAULT_MESH.to_owned());
                let grid = self.configured_grid().with_counts(probe_count, round_probe_count);
                match self.adaptive_grid(adaptive, grid)? {
                    Some(adapted) => self.keep_adaptive_mesh(adapted),
                    None => {
                        let mesh = Mesh { grid, points: grid.heights(-0.01) };
                        self.store_mesh(&profile, mesh.clone());
                        self.active_mesh = Some((profile, mesh));
                    }
                }
            }
            CalibrationCommand::BedMeshLoad { profile } if self.bed_mesh => {
                let Some(mesh) = self.meshes.get(&profile) else {
                    return Err(CommandError::new(format!("bed_mesh: Unknown profile [{profile}]")));
                };
                self.active_mesh = Some((profile, mesh.clone()));
            }
            CalibrationCommand::BedMeshClear if self.bed_mesh => self.active_mesh = None,
            // Klipper only answers with a message when there is no mesh or the name is `default`.
            CalibrationCommand::BedMeshSave { profile } if self.bed_mesh => {
                if let Some((_, mesh)) = self.active_mesh.clone().filter(|_| profile != DEFAULT_MESH) {
                    self.store_mesh(&profile, mesh);
                }
            }
            CalibrationCommand::BedMeshRemove { profile } if self.bed_mesh => {
                if self.meshes.remove(&profile).is_some() {
                    self.pending.insert(format!("bed_mesh {profile}"), None);
                }
            }
            other => return Err(CommandError::new(format!("Unknown command:\"{}\"", command_name(&other)))),
        }
        Ok(())
    }

    /// `Z_OFFSET_APPLY_PROBE`: puts the babystep (`gcode_move` `homing_origin` z) into the probe's config and
    /// returns the console text. Klipper registers it only with `can_set_z_offset` (probe.py l.58-67) or on an Eddy
    /// probe (pe l.115-117) and does not look at the print state.
    /// - probe.py l.171-185: `offset == 0` answers "Nothing to do: Z Offset is 0"; else `z_offset - offset`, "%.3f".
    /// - pe l.316-329: the same zero check, then `METHOD=tap` (case-insensitive) moves `tap_z_offset`, else the
    ///   `calibrate` table.
    pub fn apply_z_offset(&mut self, babystep: f64, tap: bool) -> Result<String, CommandError> {
        if !self.probe {
            return Err(CommandError::new("Unknown command:\"Z_OFFSET_APPLY_PROBE\""));
        }
        if babystep == 0.0 {
            return Ok("Nothing to do: Z Offset is 0".to_owned());
        }
        let Some(eddy) = &self.eddy else {
            let z_offset = format!("{:.3}", self.probe_z_offset - babystep);
            let text = format!("probe: z_offset: {z_offset}\n{SAVE_CONFIG_HINT_RESTART}");
            self.set_pending(self.variant.section(), Map::from_iter([("z_offset".to_owned(), json!(z_offset))]));
            return Ok(text);
        };
        let section = EddyProbe::section_name();
        if tap {
            let (option, value) = eddy.shifted_tap_z_offset(babystep);
            let text = format!("{section}: tap_z_offset: {value}\n{SAVE_CONFIG_HINT_RESTART}");
            self.set_eddy_pending((option, value));
            return Ok(text);
        }
        let table = eddy.shifted_table(babystep);
        self.set_eddy_pending(table);
        Ok(SAVE_CONFIG_HINT_EDDY.to_owned())
    }

    /// `Z_OFFSET_APPLY_ENDSTOP`: `position_endstop - offset` (`manual_probe.py` l.120-134).
    pub fn apply_z_offset_to_endstop(&mut self, babystep: f64) -> Result<String, CommandError> {
        let Some(position) = self.position_endstop else {
            return Err(CommandError::new("Unknown command:\"Z_OFFSET_APPLY_ENDSTOP\""));
        };
        if babystep == 0.0 {
            return Ok("Nothing to do: Z Offset is 0".to_owned());
        }
        let position = format!("{:.3}", position - babystep);
        let text = format!("{Z_STEPPER_SECTION}: position_endstop: {position}\n{SAVE_CONFIG_HINT_RESTART}");
        self.set_pending(Z_STEPPER_SECTION, Map::from_iter([(POSITION_ENDSTOP.to_owned(), json!(position))]));
        Ok(text)
    }

    /// Puts options of a section on the list of `SAVE_CONFIG` (`configfile.set`), keeping what is there.
    pub fn set_pending(&mut self, section: &str, options: Map<String, Value>) {
        self.pending.entry(section.to_owned()).or_default().get_or_insert_with(Map::new).extend(options);
    }

    /// `configfile.remove_section` and `set`: the section holds only these options (`endstop_phase.py` l.185-188).
    pub fn replace_pending(&mut self, section: &str, options: Map<String, Value>) {
        self.pending.insert(section.to_owned(), Some(options));
    }

    fn set_eddy_pending(&mut self, (option, value): (&str, String)) {
        self.pending
            .entry(EddyProbe::section_name().to_owned())
            .or_default()
            .get_or_insert_with(Map::new)
            .insert(option.to_owned(), json!(value));
    }

    fn configured_grid(&self) -> MeshGrid {
        self.mesh_config.unwrap_or_else(|| MeshGrid::configured(false))
    }

    fn store_mesh(&mut self, profile: &str, mesh: Mesh) {
        self.pending.insert(format!("bed_mesh {profile}"), Some(mesh.grid.profile_section(&mesh.points)));
        self.meshes.insert(profile.to_owned(), mesh);
    }

    /// `set_adaptive_mesh` (`bed_mesh.py` l.453-463): `None` means the full mesh, which Klipper saves as a profile.
    fn adaptive_grid(&mut self, adaptive: bool, grid: MeshGrid) -> Result<Option<MeshGrid>, CommandError> {
        if !adaptive {
            return Ok(None);
        }
        match &self.exclude_objects {
            ExcludeObjects::Disabled => {
                self.console.push("Exclude objects not enabled. Using full mesh...".to_owned()); // l.458
                Ok(None)
            }
            ExcludeObjects::Defined { objects: 0, .. } => Ok(None), // l.461-462: nothing defined, no message
            ExcludeObjects::Defined { objects, points } => {
                let (adapted, lines) = grid.adapted(*objects, points);
                self.console.extend(lines);
                Ok(Some(adapted))
            }
            // gcode.py l.230: any other exception is reported like this (the command text is made up as typed).
            ExcludeObjects::WithoutPolygon => {
                Err(CommandError::new("Internal error on command:\"BED_MESH_CALIBRATE\""))
            }
        }
    }

    /// An adaptive run leaves `_profile_name` at `None` (l.561): the mesh is active under `adaptive-<id>`, is no
    /// profile (l.787-788) and nothing is pending.
    fn keep_adaptive_mesh(&mut self, grid: MeshGrid) {
        self.adaptive_runs += 1;
        let name = format!("adaptive-{:X}", ADAPTIVE_ID_BASE + self.adaptive_runs * 0x1F0);
        self.active_mesh = Some((name, Mesh { grid, points: grid.heights(-0.01) }));
    }

    /// atc l.158-242; Klipper moves first, so the homing error comes after the checks of the arguments.
    fn start_axis_twist(&mut self, axis: &str, sample_count: i64, homed: bool) -> Result<(), CommandError> {
        let run = axis_twist::Run::start(axis, sample_count)?;
        if self.is_waiting() {
            return Err(CommandError::new("Already in a manual Z probe. Use ABORT to abort it."));
        }
        must_be_homed(homed)?;
        self.console.extend(run.point_lines(START_HEIGHT));
        self.twist_run = Some(run);
        self.manual_probe = Some(ManualProbe::new(ProbePurpose::AxisTwist));
        Ok(())
    }

    /// `ACCEPT` of a point (mp l.287-297: an unchanged or raised nozzle cancels, atc l.301-306).
    fn accept_axis_twist(&mut self, z: f64) {
        let Some(run) = self.twist_run.take() else { return };
        if z >= START_HEIGHT {
            self.console.push(
                "Manual probe failed! Use TESTZ commands to position the\nnozzle prior to running ACCEPT.".to_owned(),
            );
            self.console.push(axis_twist::Run::cancelled_line());
            return;
        }
        let (next, step) = run.accept(START_HEIGHT, z);
        match step {
            axis_twist::Step::Next(lines) => {
                self.console.extend(lines);
                self.manual_probe = Some(ManualProbe::new(ProbePurpose::AxisTwist));
            }
            axis_twist::Step::Done(lines, compensation) => {
                self.console.extend(lines);
                self.set_pending(axis_twist::SECTION, compensation.options());
                self.twist_saved_pending = Some(compensation);
            }
        }
        self.twist_run = next;
    }

    /// `PROBE_EDDY_CURRENT_CALIBRATE`: the paper test, or with `MANUAL_METHOD=tap` the tap probe in its place
    /// (mp l.215-222: the helper runs `NEXT` and `ACCEPT` itself, so no paper test waits).
    fn calibrate_eddy_heights(&mut self, method: Option<&str>, homed: bool) -> Result<(), CommandError> {
        let Some(method) = method.filter(|method| *method != "manual") else {
            return self.start_probe(ProbePurpose::EddyHeights, homed);
        };
        self.verify_no_manual_probe()?;
        if method != "tap" {
            return Err(CommandError::new("Not supported manual method")); // mp l.88-90
        }
        must_be_homed(homed)?;
        // The probe fails inside the callback: the error goes to the console and the command itself succeeds
        // (mp l.191-200, pe l.804-806).
        if self.eddy.as_ref().is_some_and(EddyProbe::has_tap_threshold) {
            self.save_eddy_heights();
        } else {
            self.console.push("!! Tap not configured".to_owned());
        }
        Ok(())
    }

    /// The measured `calibrate` table and, with a drift sensor, the Z calibration temperature (tp l.540-550).
    fn save_eddy_heights(&mut self) {
        if let Some(drift) = &self.drift {
            let outcome = drift.note_z_calibration();
            self.apply_drift_outcome(outcome);
        }
        self.set_eddy_pending(EddyProbe::measured_table());
    }

    /// `TEMPERATURE_PROBE_CALIBRATE` after the mux key: Klipper's order of checks (tp l.334-366).
    fn start_drift(
        &mut self,
        line: &str,
        probe: Option<&str>,
        target: Option<&str>,
        step: Option<&str>,
        homed: bool,
    ) -> Result<(), CommandError> {
        DriftProbe::check_probe(line, probe)?;
        if !homed {
            return Err(CommandError::new("Printer must be homed before calibration")); // tp l.296-305
        }
        self.verify_no_manual_probe()?;
        if let Some(drift) = self.drift.as_mut() {
            drift.begin(line, target, step)?;
        }
        self.manual_probe = Some(ManualProbe::new(ProbePurpose::DriftSample));
        Ok(())
    }

    fn verify_no_manual_probe(&self) -> Result<(), CommandError> {
        if self.is_waiting() { Err(eddy_drift::already_probing()) } else { Ok(()) }
    }

    fn drift_running(&self) -> bool {
        self.drift.as_ref().is_some_and(DriftProbe::in_calibration)
    }

    fn apply_drift_outcome(&mut self, outcome: Outcome) {
        self.console.extend(outcome.lines);
        if !outcome.pending.is_empty() {
            self.set_pending(eddy_drift::SECTION, outcome.pending);
        }
    }

    /// The coil temperature moves with the simulated time; a due sample starts its paper test by itself, unless one
    /// is running (tp l.157-168).
    pub fn advance(&mut self, seconds: f64) {
        let Some(drift) = self.drift.as_mut() else { return };
        drift.advance(seconds);
        if drift.take_due_sample() && !self.is_waiting() {
            self.manual_probe = Some(ManualProbe::new(ProbePurpose::DriftSample));
        }
    }

    /// What the Eddy setup registers in Klipper, with the help text of the source: the drift commands `NEXT` and
    /// `COMPLETE` only while a calibration runs (tp l.369-377, l.252-254).
    pub fn help_commands(&self) -> Vec<(&'static str, &'static str)> {
        if self.eddy.is_none() {
            return Vec::new();
        }
        let mut commands = vec![
            ("LDC_CALIBRATE_DRIVE_CURRENT", "Calibrate LDC1612 DRIVE_CURRENT register"), // ldc l.49
            ("PROBE_EDDY_CURRENT_CALIBRATE", "Calibrate eddy current probe"),            // pe l.295
            ("PROBE_EDDY_CURRENT_TAP_CALIBRATE", "Calibrate tap_threshold for 'tap' probing"), // pe l.401
            ("TEMPERATURE_PROBE_CALIBRATE", "Calibrate probe temperature drift compensation"), // tp l.332
            ("SET_KINEMATIC_POSITION", "Force a low-level kinematic position"),          // force_move l.117
            ("SET_STEPPER_ENABLE", "Enable/disable individual stepper by name"),         // stepper_enable l.130
        ];
        if self.drift_running() {
            // `COMPLETE` is registered with the help of `NEXT` (tp l.376).
            commands.push(("TEMPERATURE_PROBE_NEXT", "Sample next probe drift temperature"));
            commands.push(("TEMPERATURE_PROBE_COMPLETE", "Sample next probe drift temperature"));
        }
        commands
    }

    /// The reading of the drift sensor for the temperature store.
    pub fn drift_temperature(&self) -> Option<f64> {
        self.drift.as_ref().map(DriftProbe::temperature)
    }

    fn start_probe(&mut self, purpose: ProbePurpose, homed: bool) -> Result<(), CommandError> {
        if self.is_waiting() {
            return Err(CommandError::new("Already in a manual Z probe. Use ABORT to abort it."));
        }
        must_be_homed(homed)?;
        self.manual_probe = Some(ManualProbe::new(purpose));
        Ok(())
    }

    fn probing(&mut self) -> Result<&mut ManualProbe, CommandError> {
        self.manual_probe.as_mut().ok_or_else(|| CommandError::new("Unknown command:\"TESTZ\""))
    }

    fn accept_probe(&mut self) {
        let Some(probe) = self.manual_probe.take() else { return };
        if probe.purpose == ProbePurpose::EddyHeights {
            self.save_eddy_heights();
        }
        if probe.purpose == ProbePurpose::DriftSample {
            let outcome = self.drift.as_mut().map_or_default(|drift| drift.take_sample(probe.z));
            self.apply_drift_outcome(outcome);
        }
        if probe.purpose == ProbePurpose::AxisTwist {
            self.accept_axis_twist(probe.z);
        }
        if let (ProbePurpose::EndstopPosition, Some(position)) = (probe.purpose, self.position_endstop) {
            // `position_endstop - z` (`manual_probe.py` l.106-118); the start height stands for Z 0 here.
            let position = format!("{:.3}", position + START_HEIGHT - probe.z);
            self.set_pending(Z_STEPPER_SECTION, Map::from_iter([(POSITION_ENDSTOP.to_owned(), json!(position))]));
        }
        if probe.purpose == ProbePurpose::ProbeOffset {
            // The probe triggered at the start height; the nozzle touched the paper at `z`.
            let z_offset = PROBE_Z_OFFSET + START_HEIGHT - probe.z;
            self.pending
                .entry(self.variant.section().to_owned())
                .or_default()
                .get_or_insert_with(Map::new)
                .insert("z_offset".to_owned(), json!(format!("{z_offset:.3}")));
        }
    }

    /// Like `bed_screws.py`: all screws in a row without adjustment end the helper; `ADJUSTED` starts the count over.
    fn accept_screw(&mut self, adjusted: bool) {
        let Some(mut screws) = self.bed_screws.take() else { return };
        screws.accepted = if adjusted { 0 } else { screws.accepted + 1 };
        if screws.accepted < SCREWS.len() as i64 {
            screws.current = (screws.current + 1) % SCREWS.len();
            self.bed_screws = Some(screws);
        }
    }

    fn is_waiting(&self) -> bool {
        self.manual_probe.is_some() || self.bed_screws.is_some()
    }

    /// `SAVE_CONFIG` writes everything pending.
    pub fn save(&mut self) {
        let probe_z_offset = self
            .pending
            .get(self.variant.section())
            .and_then(Option::as_ref)
            .and_then(|options| options.get("z_offset"));
        if let Some(z_offset) = probe_z_offset.and_then(Value::as_str).and_then(|text| text.parse().ok()) {
            self.probe_z_offset = z_offset;
        }
        let position = self.pending.get(Z_STEPPER_SECTION).and_then(Option::as_ref);
        let position = position.and_then(|options| options.get(POSITION_ENDSTOP)).and_then(Value::as_str);
        if let Some(position) = position.and_then(|text| text.parse().ok()) {
            self.position_endstop = Some(position);
        }
        let written = self.pending.remove(EddyProbe::section_name()).flatten();
        if let (Some(eddy), Some(options)) = (self.eddy.as_mut(), written) {
            eddy.write(&options);
        }
        let drift_written = self.pending.remove(eddy_drift::SECTION).flatten();
        if let (Some(drift), Some(options)) = (self.drift.as_mut(), drift_written) {
            drift.write(&options);
        }
        if self.pending.contains_key(axis_twist::SECTION) {
            self.twist_saved = self.twist_saved_pending.take();
        }
        self.pending.clear();
    }

    pub fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }

    pub fn pending_json(&self) -> Value {
        json!(self.pending)
    }

    pub fn status(&self) -> Map<String, Value> {
        let mut objects = Map::new();
        let probe = self.manual_probe.as_ref();
        let tried = |pick: fn(&ManualProbe, f64) -> Option<f64>| probe.and_then(|probe| pick(probe, probe.z));
        objects.insert(
            "manual_probe".to_owned(),
            json!({
                "is_active": probe.is_some(),
                "z_position": probe.map(|probe| round(probe.z, 3)),
                "z_position_lower": tried(ManualProbe::below),
                "z_position_upper": tried(ManualProbe::above),
            }),
        );
        if let Some(drift) = &self.drift {
            objects.insert(eddy_drift::SECTION.to_owned(), drift.status());
        }
        if self.probe {
            objects.insert(
                "probe".to_owned(),
                json!({
                    "name": self.variant.section(),
                    "last_query": false,
                    "last_probe_position": [0.0, 0.0, 0.0, 0.0],
                    "last_z_result": 0.0,
                }),
            );
        }
        if self.bed_mesh {
            let profiles: Map<String, Value> = self
                .meshes
                .iter()
                .map(|(name, mesh)| (name.clone(), json!({ "points": mesh.points, "mesh_params": mesh.grid.params() })))
                .collect();
            // Without a mesh Klipper reports an empty name, zero corners and `[[]]`.
            let (name, points, min, max) = match &self.active_mesh {
                Some((name, mesh)) => {
                    let (min, max) = mesh.grid.extent();
                    (name.as_str(), json!(mesh.points), min, max)
                }
                None => ("", json!([[]]), [0.0; 2], [0.0; 2]),
            };
            objects.insert(
                "bed_mesh".to_owned(),
                json!({
                    "profile_name": name,
                    "mesh_min": min,
                    "mesh_max": max,
                    "probed_matrix": points,
                    "mesh_matrix": points,
                    "profiles": profiles,
                }),
            );
        }
        if self.screws {
            let screws = self.bed_screws;
            objects.insert(
                "bed_screws".to_owned(),
                json!({
                    "is_active": screws.is_some(),
                    "state": screws.map(|_| "adjust"),
                    "current_screw": screws.map_or(0, |screws| screws.current),
                    "accepted_screws": screws.map_or(0, |screws| screws.accepted),
                }),
            );
            objects.insert("screws_tilt_adjust".to_owned(), self.screw_tilt_json());
        }
        objects
    }

    /// The raw text of the file for the sections where it differs from `settings` (Eddy: no defaults).
    pub fn raw_config_sections(&self) -> Map<String, Value> {
        let eddy = self.eddy.as_ref().map(|eddy| (EddyProbe::section_name().to_owned(), eddy.raw()));
        let twist =
            self.axis_twist.then(|| (axis_twist::SECTION.to_owned(), axis_twist::raw(self.twist_saved.as_ref())));
        let drift = self.drift.as_ref().map(|drift| (eddy_drift::SECTION.to_owned(), drift.raw()));
        eddy.into_iter().chain(drift).chain(twist).collect()
    }

    fn screw_tilt_json(&self) -> Value {
        let results: Map<String, Value> = if self.screw_results {
            SCREW_TILT
                .iter()
                .enumerate()
                .map(|(index, (sign, minutes))| {
                    // Assumed: the person turned the screws as told after each run.
                    let residue = SCREW_RESIDUE.powi(self.screw_runs);
                    let z = 2.5 - index as f64 * 0.04 * residue;
                    let adjust = format_turns(minutes * residue);
                    (
                        format!("screw{}", index + 1),
                        json!({ "z": z, "sign": sign, "adjust": adjust, "is_base": index == 0 }),
                    )
                })
                .collect()
        } else {
            Map::new()
        };
        json!({ "error": false, "max_deviation": null, "results": results })
    }

    pub fn config_sections(&self) -> Map<String, Value> {
        let mut sections = Map::new();
        if let Some(drift) = &self.drift {
            sections.insert(eddy_drift::SECTION.to_owned(), drift.settings());
        }
        // Frank's Voron sets this for the first setup of the Eddy probe (`docs/Eddy_Probe.md` l.377-379); without
        // it `SET_KINEMATIC_POSITION` does not exist (force_move.py l.41-46).
        if self.drift.is_some() {
            sections.insert("force_move".to_owned(), json!({ "enable_force_move": true }));
        }
        if let Some(eddy) = &self.eddy {
            sections.insert(EddyProbe::section_name().to_owned(), eddy.settings());
        } else if self.probe {
            let [x_offset, y_offset] = self.variant.offsets();
            sections.insert(
                self.variant.section().to_owned(),
                json!({ "x_offset": x_offset, "y_offset": y_offset, "z_offset": self.probe_z_offset, "speed": 5.0 }),
            );
        }
        if self.bed_mesh {
            sections.insert("bed_mesh".to_owned(), self.configured_grid().config_section());
        }
        if self.axis_twist {
            sections.insert(axis_twist::SECTION.to_owned(), axis_twist::settings(self.twist_saved.as_ref()));
        }
        if self.screws {
            let mut screws = Map::new();
            for (index, (name, position)) in SCREWS.iter().enumerate() {
                screws.insert(format!("screw{}", index + 1), json!(position));
                screws.insert(format!("screw{}_name", index + 1), json!(name));
            }
            sections.insert("bed_screws".to_owned(), Value::Object(screws.clone()));
            screws.insert("screw_thread".to_owned(), json!("CW-M3"));
            sections.insert("screws_tilt_adjust".to_owned(), Value::Object(screws));
        }
        sections
    }
}

/// `%02d:%02d` of full turns and minutes (`screws_tilt_adjust.py` l.113-121); `minutes` counts from a full turn of 60.
fn format_turns(minutes: f64) -> String {
    let rounded = minutes.round() as i64;
    let per_turn = MINUTES_PER_TURN as i64;
    format!("{:02}:{:02}", rounded / per_turn, rounded % per_turn)
}

fn must_be_homed(homed: bool) -> Result<(), CommandError> {
    if homed { Ok(()) } else { Err(CommandError::new("Must home axis first")) }
}

fn command_name(command: &CalibrationCommand) -> &'static str {
    match command {
        CalibrationCommand::ProbeCalibrate => "PROBE_CALIBRATE",
        CalibrationCommand::ZEndstopCalibrate => "Z_ENDSTOP_CALIBRATE",
        CalibrationCommand::ZOffsetApplyEndstop => "Z_OFFSET_APPLY_ENDSTOP",
        CalibrationCommand::EddyDriveCurrent { .. } => "LDC_CALIBRATE_DRIVE_CURRENT",
        CalibrationCommand::EddyCalibrate { .. } => "PROBE_EDDY_CURRENT_CALIBRATE",
        CalibrationCommand::EddyTap(_) => "PROBE_EDDY_CURRENT_TAP_CALIBRATE",
        CalibrationCommand::DriftCalibrate { .. } => "TEMPERATURE_PROBE_CALIBRATE",
        CalibrationCommand::DriftNext => "TEMPERATURE_PROBE_NEXT",
        CalibrationCommand::DriftComplete => "TEMPERATURE_PROBE_COMPLETE",
        CalibrationCommand::ZOffsetApplyProbe { .. } => "Z_OFFSET_APPLY_PROBE",
        CalibrationCommand::ManualProbe => "MANUAL_PROBE",
        CalibrationCommand::TestZ(_) => "TESTZ",
        CalibrationCommand::Accept => "ACCEPT",
        CalibrationCommand::Adjusted => "ADJUSTED",
        CalibrationCommand::Abort => "ABORT",
        CalibrationCommand::BedScrewsAdjust => "BED_SCREWS_ADJUST",
        CalibrationCommand::ScrewsTiltCalculate => "SCREWS_TILT_CALCULATE",
        CalibrationCommand::BedMeshCalibrate { .. } => "BED_MESH_CALIBRATE",
        CalibrationCommand::AxisTwistCalibrate { .. } => "AXIS_TWIST_COMPENSATION_CALIBRATE",
        CalibrationCommand::BedMeshLoad { .. }
        | CalibrationCommand::BedMeshSave { .. }
        | CalibrationCommand::BedMeshRemove { .. } => "BED_MESH_PROFILE",
        CalibrationCommand::BedMeshClear => "BED_MESH_CLEAR",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bed_mesh::MESH_COUNT;

    fn printer() -> Calibration {
        Calibration::new(true, false, true, true)
    }

    #[test]
    fn manual_probe_bisects_between_heights_tried() {
        let mut calibration = printer();
        calibration.apply(CalibrationCommand::ProbeCalibrate, true).unwrap();
        calibration.apply(CalibrationCommand::TestZ(TestZ::By(-1.0)), true).unwrap();
        calibration.apply(CalibrationCommand::TestZ(TestZ::Up { half: true }), true).unwrap();
        let status = &calibration.status()["manual_probe"];
        assert_eq!(status["z_position"], 1.2);
        assert_eq!(status["z_position_lower"], 1.0);
        assert_eq!(status["z_position_upper"], 2.0);

        calibration.apply(CalibrationCommand::Accept, true).unwrap();
        assert_eq!(calibration.status()["manual_probe"]["is_active"], false);
        assert_eq!(calibration.pending_json()["probe"]["z_offset"], "1.800");
    }

    #[test]
    fn mode_commands_are_unknown_outside_the_mode() {
        let mut calibration = printer();
        assert!(calibration.apply(CalibrationCommand::Accept, true).is_err());
        assert!(calibration.apply(CalibrationCommand::TestZ(TestZ::By(0.1)), true).is_err());
        assert!(calibration.apply(CalibrationCommand::ProbeCalibrate, false).is_err());
    }

    #[test]
    fn bed_screws_end_after_every_screw_was_accepted_in_a_row() {
        let mut calibration = printer();
        calibration.apply(CalibrationCommand::BedScrewsAdjust, true).unwrap();
        calibration.apply(CalibrationCommand::Accept, true).unwrap();
        calibration.apply(CalibrationCommand::Adjusted, true).unwrap();
        assert_eq!(calibration.status()["bed_screws"]["current_screw"], 2);
        assert_eq!(calibration.status()["bed_screws"]["accepted_screws"], 0);
        for _ in SCREWS {
            calibration.apply(CalibrationCommand::Accept, true).unwrap();
        }
        assert_eq!(calibration.status()["bed_screws"]["is_active"], false);
    }

    #[test]
    fn mesh_calibration_is_active_and_pending() {
        let mut calibration = printer();
        calibration
            .apply(
                CalibrationCommand::BedMeshCalibrate {
                    profile: None,
                    probe_count: None,
                    round_probe_count: None,
                    adaptive: false,
                },
                true,
            )
            .unwrap();
        assert_eq!(calibration.status()["bed_mesh"]["profile_name"], "default");
        assert!(calibration.has_pending());
        assert_eq!(calibration.status()["bed_mesh"]["probed_matrix"].as_array().unwrap().len(), MESH_COUNT);
        calibration.apply(CalibrationCommand::BedMeshClear, true).unwrap();
        assert_eq!(calibration.status()["bed_mesh"]["profile_name"], "");
        assert_eq!(calibration.status()["bed_mesh"]["probed_matrix"], json!([[]]));
        calibration.save();
        assert!(!calibration.has_pending());
    }

    #[test]
    fn a_dense_scan_reports_its_grid() {
        let mut calibration = printer();

        calibration
            .apply(
                CalibrationCommand::BedMeshCalibrate {
                    profile: Some("dense".into()),
                    probe_count: Some((30, 40)),
                    round_probe_count: Some(31),
                    adaptive: false,
                },
                true,
            )
            .unwrap();

        let status = calibration.status();
        assert_eq!(status["bed_mesh"]["probed_matrix"].as_array().unwrap().len(), 40);
        assert_eq!(status["bed_mesh"]["probed_matrix"][0].as_array().unwrap().len(), 30);
        assert_eq!(status["bed_mesh"]["profiles"]["dense"]["mesh_params"]["x_count"], 30);
        assert_eq!(calibration.pending_json()["bed_mesh dense"]["y_count"], "40");
    }

    #[test]
    fn a_round_bed_configures_a_radius_and_scans_a_circle() {
        let mut calibration = Calibration::new(true, false, true, false).with_round_mesh();

        calibration
            .apply(
                CalibrationCommand::BedMeshCalibrate {
                    profile: None,
                    probe_count: Some((30, 40)),
                    round_probe_count: Some(31),
                    adaptive: false,
                },
                true,
            )
            .unwrap();

        let settings = calibration.config_sections();
        assert_eq!(settings["bed_mesh"]["mesh_radius"], 140.0);
        assert!(settings["bed_mesh"].get("mesh_min").is_none());
        let status = calibration.status();
        assert_eq!(status["bed_mesh"]["probed_matrix"].as_array().unwrap().len(), 31);
        assert_eq!(status["bed_mesh"]["mesh_min"], json!([10.05, 10.05]));
    }

    #[test]
    fn profiles_are_saved_and_removed_for_the_session() {
        let mut calibration = printer();
        calibration.apply(CalibrationCommand::BedMeshLoad { profile: "pei-textured".into() }, true).unwrap();
        calibration.apply(CalibrationCommand::BedMeshSave { profile: "copy".into() }, true).unwrap();
        calibration.apply(CalibrationCommand::BedMeshSave { profile: DEFAULT_MESH.into() }, true).unwrap();
        calibration.apply(CalibrationCommand::BedMeshRemove { profile: "pei-textured".into() }, true).unwrap();
        let status = calibration.status();
        let profiles = status["bed_mesh"]["profiles"].as_object().unwrap();
        assert_eq!(profiles.keys().collect::<Vec<_>>(), ["copy", "default"]);
        // Saving does not rename the active mesh, removing its profile keeps it.
        assert_eq!(status["bed_mesh"]["profile_name"], "pei-textured");
        assert_eq!(calibration.pending_json()["bed_mesh pei-textured"], Value::Null);
        assert_eq!(calibration.pending_json()["bed_mesh copy"]["x_count"], "5");
    }

    fn eddy_printer() -> Calibration {
        Calibration::new(true, true, true, false)
    }

    fn eddy_chip() -> String {
        "eddy".to_owned()
    }

    #[test]
    fn an_eddy_probe_has_no_probe_calibrate_but_the_setup_steps() {
        let mut calibration = eddy_printer();
        assert!(calibration.apply(CalibrationCommand::ProbeCalibrate, true).is_err());
        calibration.apply(CalibrationCommand::EddyDriveCurrent { chip: eddy_chip() }, true).unwrap();
        assert_eq!(calibration.pending_json()["probe_eddy_current eddy"]["reg_drive_current"], "16");
        assert!(calibration.apply(CalibrationCommand::EddyDriveCurrent { chip: "other".into() }, true).is_err());
        assert!(calibration.config_sections().get("probe").is_none());
    }

    #[test]
    fn the_z_heights_go_through_the_paper_test_and_leave_the_table_pending() {
        let mut calibration = eddy_printer();
        calibration.apply(CalibrationCommand::EddyCalibrate { chip: eddy_chip(), method: None }, true).unwrap();
        assert_eq!(calibration.status()["manual_probe"]["is_active"], true);
        assert!(!calibration.has_pending());
        calibration.apply(CalibrationCommand::Accept, true).unwrap();
        let table = calibration.pending_json()["probe_eddy_current eddy"]["calibrate"].clone();
        assert!(table.as_str().unwrap().contains(':'));
        calibration.save();
        assert!(!calibration.has_pending());
        assert_eq!(calibration.raw_config_sections()["probe_eddy_current eddy"]["calibrate"], table);
    }

    #[test]
    fn verify_leaves_the_tap_threshold_pending_and_saving_writes_it_to_the_file() {
        let mut calibration = eddy_printer();
        let raw = |calibration: &Calibration| calibration.raw_config_sections()["probe_eddy_current eddy"].clone();
        assert!(raw(&calibration).get("tap_threshold").is_none());
        for step in [TapStep::Guess, TapStep::Refine] {
            calibration.apply(CalibrationCommand::EddyTap(step), true).unwrap();
            assert!(!calibration.has_pending());
        }
        calibration.apply(CalibrationCommand::EddyTap(TapStep::Verify), true).unwrap();
        assert_eq!(calibration.pending_json()["probe_eddy_current eddy"]["tap_threshold"], "0.582");
        calibration.save();
        assert_eq!(raw(&calibration)["tap_threshold"], "0.582");
    }

    fn twist_printer() -> Calibration {
        Calibration::new(true, true, true, true).with_axis_twist()
    }

    fn twist(axis: &str, sample_count: i64) -> CalibrationCommand {
        CalibrationCommand::AxisTwistCalibrate { axis: axis.to_owned(), sample_count }
    }

    #[test]
    fn axis_twist_walks_through_the_points_and_leaves_the_result_pending() {
        let mut calibration = twist_printer();
        assert_eq!(calibration.config_sections()["axis_twist_compensation"]["calibrate_start_x"], 30.0);
        assert!(calibration.config_sections()["axis_twist_compensation"].get("z_compensations").is_none());
        calibration.apply(twist("X", 3), true).unwrap();
        assert!(calibration.take_console()[0].ends_with("Probing point 1 of 3"));
        for (point, drop) in [(2, 0.1), (3, 0.2), (0, 0.15)] {
            assert_eq!(calibration.status()["manual_probe"]["is_active"], true);
            calibration.apply(CalibrationCommand::TestZ(TestZ::By(-drop)), true).unwrap();
            calibration.apply(CalibrationCommand::Accept, true).unwrap();
            let lines = calibration.take_console();
            if point != 0 {
                assert!(lines[0].ends_with(&format!("Probing point {point} of 3")), "{lines:?}");
                assert!(!calibration.has_pending());
            } else {
                assert!(lines[1].contains("Calibration complete, offsets: ["), "{lines:?}");
            }
        }
        assert_eq!(calibration.status()["manual_probe"]["is_active"], false);
        let pending = &calibration.pending_json()["axis_twist_compensation"];
        assert_eq!(pending["compensation_start_x"], "30.0");
        assert_eq!(pending["compensation_end_x"], "270.0");
        assert_eq!(pending["z_compensations"].as_str().unwrap().split(", ").count(), 3);
        calibration.save();
        let saved = &calibration.config_sections()["axis_twist_compensation"];
        assert_eq!(saved["z_compensations"].as_array().unwrap().len(), 3);
    }

    #[test]
    fn axis_twist_abort_ends_without_pending_and_wrong_calls_fail_like_klipper() {
        let mut calibration = twist_printer();
        assert!(calibration.apply(twist("X", 3), false).unwrap_err().message().contains("Must home"));
        assert!(calibration.apply(twist("Y", 3), true).unwrap_err().message().contains("calibrate_start_y"));
        assert!(calibration.apply(twist("x", 3), true).unwrap_err().message().contains("Invalid axis"));
        assert!(calibration.apply(twist("X", 1), true).unwrap_err().message().contains("at least 2"));
        assert!(calibration.take_console().is_empty());
        calibration.apply(twist("X", 3), true).unwrap();
        calibration.take_console();
        calibration.apply(CalibrationCommand::Abort, true).unwrap();
        assert!(calibration.take_console()[0].contains("Probe cancelled, calibration aborted"));
        assert!(!calibration.has_pending());
        assert_eq!(calibration.status()["manual_probe"]["is_active"], false);
        assert!(printer().apply(twist("X", 3), true).is_err(), "no section, no command");
    }

    fn adaptive() -> CalibrationCommand {
        CalibrationCommand::BedMeshCalibrate {
            profile: None,
            probe_count: None,
            round_probe_count: None,
            adaptive: true,
        }
    }

    #[test]
    fn adaptive_mesh_without_objects_is_the_full_mesh_and_a_profile() {
        let mut calibration = printer();
        calibration.set_exclude_objects(ExcludeObjects::Defined { objects: 0, points: Vec::new() });
        calibration.apply(adaptive(), true).unwrap();
        assert!(calibration.take_console().is_empty());
        assert_eq!(calibration.status()["bed_mesh"]["profile_name"], "default");
        assert!(calibration.has_pending());
    }

    #[test]
    fn adaptive_mesh_without_the_module_says_so_and_takes_the_full_mesh() {
        let mut calibration = printer();
        calibration.apply(adaptive(), true).unwrap();
        assert_eq!(calibration.take_console(), ["Exclude objects not enabled. Using full mesh..."]);
        assert_eq!(calibration.status()["bed_mesh"]["profile_name"], "default");
        assert!(calibration.has_pending());
    }

    #[test]
    fn adaptive_mesh_covers_the_objects_and_is_no_profile() {
        let mut calibration = printer();
        let points = vec![[70.0, 70.0], [230.0, 70.0], [230.0, 175.0], [70.0, 175.0]];
        calibration.set_exclude_objects(ExcludeObjects::Defined { objects: 4, points });
        calibration.apply(adaptive(), true).unwrap();
        let lines = calibration.take_console();
        assert_eq!(lines[0], "Found 4 objects");
        assert_eq!(lines[1], "Original mesh bounds: ((30.0, 30.0),(270.0, 270.0))");
        assert_eq!(lines[3], "Adapted mesh bounds: ([70.0, 70.0],[230.0, 175.0])");
        assert_eq!(lines[5], "Adapted probe count: (4,3)");
        let status = calibration.status();
        assert!(status["bed_mesh"]["profile_name"].as_str().unwrap().starts_with("adaptive-"));
        assert_eq!(status["bed_mesh"]["mesh_min"], json!([70.0, 70.0]));
        assert_eq!(status["bed_mesh"]["profiles"].as_object().unwrap().len(), 2, "only the saved profiles");
        assert!(!calibration.has_pending());
    }

    #[test]
    fn objects_without_polygon_fail_adaptive_meshes() {
        let mut calibration = printer();
        calibration.set_exclude_objects(ExcludeObjects::WithoutPolygon);
        assert!(calibration.apply(adaptive(), true).is_err());
    }

    #[test]
    fn every_screw_run_shows_smaller_adjustments() {
        let mut calibration = printer();
        let mut adjusts = Vec::new();
        for _ in 0..3 {
            calibration.apply(CalibrationCommand::ScrewsTiltCalculate, true).unwrap();
            let results = &calibration.status()["screws_tilt_adjust"]["results"];
            adjusts.push(
                (2..=4)
                    .map(|n| results[format!("screw{n}")]["adjust"].as_str().unwrap().to_owned())
                    .collect::<Vec<_>>(),
            );
        }
        assert_eq!(adjusts[0], ["00:18", "01:05", "00:02"]);
        assert_eq!(adjusts[1], ["00:05", "00:16", "00:01"]);
        assert!(adjusts[2].iter().all(|adjust| adjust.as_str() < "00:06"), "{adjusts:?}");
    }
}
