//! `[bed_tilt]` and `BED_TILT_CALIBRATE`. Source: Klipper at f7e0207 (read 2026-12-07), cited as "bt l.<n>" for
//! `klippy/extras/bed_tilt.py` and "pr l.<n>" for `probe.py`. `[bed_tilt]` has no `get_status`, so it is not in
//! `printer.objects.list`. Klipper's docs let `[bed_tilt]` and `[bed_mesh]` exclude each other, so the profile with it
//! has no mesh. The bed the made-up probe measures is the plane `BED_PLANE` (assumed).

use crate::gcode::CommandError;
use serde_json::{Map, Value, json};

pub const SECTION: &str = "bed_tilt";
/// `points` of the section: nozzle positions (the helper does not use the probe offsets, pr l.442; assumed).
const POINTS: [[f64; 2]; 3] = [[50.0, 50.0], [250.0, 50.0], [150.0, 250.0]];
/// `horizontal_move_z` (pr l.439-440) and `speed` (pr l.441) defaults.
const HORIZONTAL_MOVE_Z: f64 = 5.0;
const SPEED: f64 = 50.0;
/// The made-up bed: `bed_z = Z + X * bed_x + Y * bed_y` (assumed; the fit of bt l.60-76 recovers exactly this).
const BED_PLANE: Plane = Plane { x_adjust: 0.00025, y_adjust: -0.00012, z_adjust: 0.0431 };
/// Simulated seconds of one probing (assumed).
const POINT_SECONDS: f64 = 3.0;

struct Plane {
    x_adjust: f64,
    y_adjust: f64,
    z_adjust: f64,
}

/// The section in `configfile.settings` (defaults included, bt l.12-14).
pub fn settings() -> Value {
    json!({
        "x_adjust": 0.0,
        "y_adjust": 0.0,
        "z_adjust": 0.0,
        "points": POINTS,
        "horizontal_move_z": HORIZONTAL_MOVE_Z,
        "speed": SPEED,
    })
}

/// What a finished `BED_TILT_CALIBRATE` leaves behind.
#[derive(Debug, PartialEq)]
pub struct Outcome {
    pub console: Vec<String>,
    /// `configfile.set('bed_tilt', ...)` (bt l.40-44), strings `%.6f`.
    pub pending: Map<String, Value>,
    pub wait_seconds: f64,
    /// Where the toolhead ends: the last point at `horizontal_move_z` (pr l.485-486, 495-498).
    pub moved_to: [f64; 3],
}

/// `BED_TILT_CALIBRATE` (bt l.55-56, pr l.469-510): the first move lifts Z, then each point is moved to and probed
/// (`probe: at …`, pr l.374). An axis that is not homed fails in the kinematics like any move (`Must home axis first`
/// with the end position of the move, `toolhead.py` l.62-65); the Z move comes first. `x_offset` and `y_offset` are the
/// probe's, `position` is `x y z e`.
pub fn calibrate(homed: [bool; 3], position: [f64; 4], offsets: (f64, f64)) -> Result<Outcome, CommandError> {
    let must_home = |x: f64, y: f64| {
        CommandError::new(format!("Must home axis first: {x:.3} {y:.3} {HORIZONTAL_MOVE_Z:.3} [{:.3}]", position[3]))
    };
    if !homed[2] {
        return Err(must_home(position[0], position[1]));
    }
    let [x, y] = POINTS[0];
    if !homed[0] || !homed[1] {
        return Err(must_home(x, y));
    }
    let mut console = Vec::new();
    for [x, y] in POINTS {
        let (bed_x, bed_y) = (x + offsets.0, y + offsets.1);
        let bed_z = BED_PLANE.z_adjust + BED_PLANE.x_adjust * bed_x + BED_PLANE.y_adjust * bed_y;
        console.push(format!("// probe: at {bed_x:.3},{bed_y:.3} bed will contact at z={bed_z:.6}"));
    }
    let Plane { x_adjust, y_adjust, z_adjust } = BED_PLANE;
    // `respond_info` of one message (bt l.78-84); the lines are stripped.
    console.push(format!(
        "// x_adjust: {x_adjust:.6} y_adjust: {y_adjust:.6} z_adjust: {z_adjust:.6}\n\
         // The above parameters have been applied to the current\n\
         // session. The SAVE_CONFIG command will update the printer\n\
         // config file and restart the printer."
    ));
    let pending = Map::from_iter([
        ("x_adjust".to_owned(), json!(format!("{x_adjust:.6}"))),
        ("y_adjust".to_owned(), json!(format!("{y_adjust:.6}"))),
        ("z_adjust".to_owned(), json!(format!("{z_adjust:.6}"))),
    ]);
    let [last_x, last_y] = POINTS[POINTS.len() - 1];
    Ok(Outcome {
        console,
        pending,
        wait_seconds: POINT_SECONDS * POINTS.len() as f64,
        moved_to: [last_x, last_y, HORIZONTAL_MOVE_Z],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT_REST: [f64; 4] = [10.0, 20.0, 30.0, 0.0];

    #[test]
    fn the_result_is_the_plane_of_the_bed_with_klippers_message_and_pending_strings() {
        let outcome = calibrate([true; 3], AT_REST, (23.0, -22.5)).unwrap();
        assert_eq!(outcome.console.len(), 4);
        assert_eq!(outcome.console[0], "// probe: at 73.000,27.500 bed will contact at z=0.058050");
        assert!(
            outcome.console[3]
                .starts_with("// x_adjust: 0.000250 y_adjust: -0.000120 z_adjust: 0.043100\n// The above")
        );
        assert_eq!(outcome.pending["x_adjust"], "0.000250");
        assert_eq!(outcome.pending["y_adjust"], "-0.000120");
        assert_eq!(outcome.pending["z_adjust"], "0.043100");
        assert_eq!(outcome.moved_to, [150.0, 250.0, 5.0]);
    }

    #[test]
    fn unhomed_axes_fail_like_a_move_with_z_first() {
        let error = calibrate([true, true, false], AT_REST, (0.0, 0.0)).unwrap_err();
        assert_eq!(error.message(), "Must home axis first: 10.000 20.000 5.000 [0.000]");
        let error = calibrate([false, true, true], AT_REST, (0.0, 0.0)).unwrap_err();
        assert_eq!(error.message(), "Must home axis first: 50.000 50.000 5.000 [0.000]");
    }
}
