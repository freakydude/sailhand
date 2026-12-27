//! Where the toolhead goes: the modes, the origin and the saved states of Klipper's `klippy/extras/gcode_move.py` and
//! the arcs of `klippy/extras/gcode_arcs.py`.

use super::command::{AxisWords, Command, Parameters};
use super::{MAX_LAYER_LINES, is_within_reach};
use std::collections::HashMap;
use std::f64::consts::TAU;

const X: usize = 0;
const Y: usize = 1;
const Z: usize = 2;
const E: usize = 3;

/// X, Y, Z and the extruder, in mm.
type Position = [f64; 4];

/// `resolution` of `[gcode_arcs]`, its default.
const MM_PER_ARC_SEGMENT: f64 = 1.0;
/// More would not fit into a layer anyway; Klipper itself has no limit.
const MAX_ARC_SEGMENTS: f64 = (MAX_LAYER_LINES + 1) as f64;

/// `GCodeMove`, as far as it decides where a move goes. Speed and the factors of `M220` and `M221` do not.
#[derive(Debug, Clone)]
pub struct Motion {
    state: State,
    plane: Plane,
    saved: HashMap<String, State>,
}

#[derive(Debug, Clone, Copy)]
struct State {
    absolute: bool,
    absolute_extrusion: bool,
    /// Where the zero of the G-code lies (`G92`).
    base: Position,
    position: Position,
}

/// The axes of the plane an arc lies in and the one it climbs along.
#[derive(Debug, Clone, Copy)]
struct Plane {
    alpha: usize,
    beta: usize,
    helical: usize,
}

const PLANE_XY: Plane = Plane { alpha: X, beta: Y, helical: Z };
const PLANE_XZ: Plane = Plane { alpha: X, beta: Z, helical: Y };
const PLANE_YZ: Plane = Plane { alpha: Y, beta: Z, helical: X };

/// The way of one command: a straight line or an arc.
#[derive(Debug, Clone, Copy)]
pub struct Path {
    from: Position,
    to: Position,
    arc: Option<Arc>,
}

#[derive(Debug, Clone, Copy)]
struct Arc {
    plane: Plane,
    center: [f64; 2],
    /// From the start to the centre.
    offset: [f64; 2],
    angle_per_segment: f64,
    segments: u32,
}

impl Motion {
    /// As `GCodeMove.__init__` leaves it.
    pub fn new() -> Self {
        let state = State { absolute: true, absolute_extrusion: true, base: [0.0; 4], position: [0.0; 4] };
        Self { state, plane: PLANE_XY, saved: HashMap::new() }
    }

    /// Carries out the command if it is about motion; gives the way if it moves.
    pub fn follow(&mut self, command: &Command) -> Option<Path> {
        match command.letter_and_number() {
            (b'G', b"0" | b"1") => return Some(self.move_straight(command.axis_words()?)),
            (b'G', b"2") => return self.move_in_arc(command.axis_words()?, true),
            (b'G', b"3") => return self.move_in_arc(command.axis_words()?, false),
            (b'G', b"17") => self.plane = PLANE_XY,
            (b'G', b"18") => self.plane = PLANE_XZ,
            (b'G', b"19") => self.plane = PLANE_YZ,
            (b'G', b"90") => self.state.absolute = true,
            (b'G', b"91") => self.state.absolute = false,
            (b'G', b"92") => self.set_position(command.axis_words()?),
            (b'M', b"82") => self.state.absolute_extrusion = true,
            (b'M', b"83") => self.state.absolute_extrusion = false,
            _ if command.is("SAVE_GCODE_STATE") => self.save(&command.parameters()?),
            _ if command.is("RESTORE_GCODE_STATE") => self.restore(&command.parameters()?),
            _ => {}
        }
        None
    }

    /// `_handle_activate_extruder`: the length of another extruder counts from zero.
    pub fn change_extruder(&mut self) {
        self.state.base[E] = self.state.position[E];
    }

    /// `cmd_G1`
    fn move_straight(&mut self, words: AxisWords) -> Path {
        let State { absolute, absolute_extrusion, base, position: from } = self.state;
        let mut to = from;
        for (axis, word) in [(X, words.x), (Y, words.y), (Z, words.z), (E, words.e)] {
            let Some(value) = word else { continue };
            // In `G91` the extruder is relative too, whatever `M82` said.
            let is_absolute = absolute && (axis != E || absolute_extrusion);
            to[axis] = value + if is_absolute { base[axis] } else { from[axis] };
        }
        self.state.position = to;
        Path { from, to, arc: None }
    }

    /// `ArcSupport._cmd_inner` and `planArc`. `None` where Klipper refuses the command: in `G91`, with `R`, or without
    /// a centre.
    fn move_in_arc(&mut self, words: AxisWords, clockwise: bool) -> Option<Path> {
        if !self.state.absolute || words.r.is_some() {
            return None;
        }
        let plane = self.plane;
        let centre_words = [words.i, words.j, words.k];
        let offset = [centre_words[plane.alpha].unwrap_or(0.0), centre_words[plane.beta].unwrap_or(0.0)];
        if offset == [0.0; 2] {
            return None;
        }

        // In the coordinates of the G-code, as Klipper does: the rounding decides whether an arc becomes a full circle.
        let base = self.state.base;
        let start: [f64; 3] = std::array::from_fn(|axis| self.state.position[axis] - base[axis]);
        let end = [words.x.unwrap_or(start[X]), words.y.unwrap_or(start[Y]), words.z.unwrap_or(start[Z])];
        let center = [start[plane.alpha] + offset[0], start[plane.beta] + offset[1]];
        let mut angle = arc_angle(offset, [end[plane.alpha] - center[0], end[plane.beta] - center[1]], clockwise);
        if angle == 0.0 && start[plane.alpha] == end[plane.alpha] && start[plane.beta] == end[plane.beta] {
            angle = TAU;
        }

        let length = (offset[0].hypot(offset[1]) * angle).hypot(end[plane.helical] - start[plane.helical]);
        let segments = (length / MM_PER_ARC_SEGMENT).floor().clamp(1.0, MAX_ARC_SEGMENTS);
        let arc = Arc {
            plane,
            center: [center[0] + base[plane.alpha], center[1] + base[plane.beta]],
            offset,
            angle_per_segment: angle / segments,
            segments: segments as u32,
        };
        let target = AxisWords { x: Some(end[X]), y: Some(end[Y]), z: Some(end[Z]), ..words };
        Some(Path { arc: Some(arc), ..self.move_straight(target) })
    }

    /// `cmd_G92`: without a value every axis becomes zero.
    fn set_position(&mut self, words: AxisWords) {
        let values = [words.x, words.y, words.z, words.e];
        let State { base, position, .. } = &mut self.state;
        if values == [None; 4] {
            *base = *position;
        }
        for (axis, value) in values.into_iter().enumerate() {
            if let Some(value) = value {
                base[axis] = position[axis] - value;
            }
        }
    }

    fn save(&mut self, parameters: &Parameters) {
        self.saved.insert(state_name(parameters).to_owned(), self.state);
    }

    /// `cmd_RESTORE_GCODE_STATE`: the toolhead goes back only with `MOVE=1`; the extruder never does, its origin moves
    /// instead.
    fn restore(&mut self, parameters: &Parameters) {
        let Some(saved) = self.saved.get(state_name(parameters)) else { return };
        let mut position = self.state.position;
        let mut base = saved.base;
        base[E] += position[E] - saved.position[E];
        let goes_back = parameters.get("MOVE").and_then(|value| value.trim().parse::<i64>().ok()).unwrap_or(0) != 0;
        if goes_back {
            position[..E].copy_from_slice(&saved.position[..E]);
        }
        self.state = State { base, position, ..*saved };
    }
}

fn state_name(parameters: &Parameters) -> &str {
    parameters.get("NAME").unwrap_or("default")
}

/// The angle an arc turns, negative for clockwise; `offset` leads from the start to the centre, `target` from the
/// centre to the end.
fn arc_angle(offset: [f64; 2], target: [f64; 2], clockwise: bool) -> f64 {
    let start = [-offset[0], -offset[1]];
    let turn = (start[0] * target[1] - start[1] * target[0]).atan2(start[0] * target[0] + start[1] * target[1]);
    let turn = if turn < 0.0 { turn + TAU } else { turn };
    if clockwise { turn - TAU } else { turn }
}

impl Path {
    /// Whether it leaves a line: X or Y moves and filament comes out. Not so travel, retraction, wipes and what no
    /// printer can reach.
    pub fn draws(&self) -> bool {
        self.to[E] > self.from[E]
            && (self.arc.is_some() || self.to[X] != self.from[X] || self.to[Y] != self.from[Y])
            && std::iter::once(self.start()).chain(self.points()).flatten().all(is_within_reach)
    }

    pub fn start(&self) -> [f64; 3] {
        [self.from[X], self.from[Y], self.from[Z]]
    }

    /// The height at the end.
    pub fn height(&self) -> f64 {
        self.to[Z]
    }

    pub fn climbs(&self) -> bool {
        self.to[Z] != self.from[Z]
    }

    /// The length of filament for each of the [`points`](Self::points).
    pub fn extrusion_per_segment(&self) -> f64 {
        (self.to[E] - self.from[E]) / f64::from(self.segments())
    }

    /// The end of every straight piece.
    pub fn points(&self) -> impl Iterator<Item = [f64; 3]> {
        (1..=self.segments()).map(|segment| match &self.arc {
            Some(arc) if segment < arc.segments => self.point_on(arc, segment),
            _ => [self.to[X], self.to[Y], self.to[Z]],
        })
    }

    fn segments(&self) -> u32 {
        self.arc.map_or(1, |arc| arc.segments)
    }

    fn point_on(&self, arc: &Arc, segment: u32) -> [f64; 3] {
        let Plane { alpha, beta, helical } = arc.plane;
        let (sin, cos) = (f64::from(segment) * arc.angle_per_segment).sin_cos();
        let climbed = (self.to[helical] - self.from[helical]) * f64::from(segment) / f64::from(arc.segments);
        let mut point = [0.0; 3];
        point[alpha] = arc.center[0] - arc.offset[0] * cos + arc.offset[1] * sin;
        point[beta] = arc.center[1] - arc.offset[0] * sin - arc.offset[1] * cos;
        point[helical] = self.from[helical] + climbed;
        point
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs the commands and gives the way of the last one.
    fn last_path(motion: &mut Motion, commands: &[&str]) -> Option<Path> {
        commands.iter().map(|line| motion.follow(&Command::split(line.as_bytes()).unwrap())).last().flatten()
    }

    fn position_after(commands: &[&str]) -> Position {
        let mut motion = Motion::new();
        last_path(&mut motion, commands);
        motion.state.position
    }

    fn extruded(commands: &[&str]) -> f64 {
        let path = last_path(&mut Motion::new(), commands).unwrap();
        path.to[E] - path.from[E]
    }

    #[track_caller]
    fn assert_close(actual: &[f64], expected: &[f64]) {
        assert_eq!(actual.len(), expected.len());
        for (a, b) in actual.iter().zip(expected) {
            assert!((a - b).abs() < 1e-9, "{actual:?} instead of {expected:?}");
        }
    }

    #[test]
    fn g0_and_g1_move_only_the_named_axes() {
        assert_eq!(position_after(&["G1 X1 Y2 Z3 E4"]), [1.0, 2.0, 3.0, 4.0]);
        assert_eq!(position_after(&["G1 X1 Y2 Z3 E4", "G0 Y5"]), [1.0, 5.0, 3.0, 4.0]);
    }

    #[test]
    fn a_move_klipper_refuses_changes_nothing() {
        assert_eq!(position_after(&["G1 X1", "G1 X5 Y1.2.3"]), [1.0, 0.0, 0.0, 0.0]);
    }

    #[test]
    fn g91_makes_every_axis_relative_until_g90() {
        assert_eq!(position_after(&["G1 X10 E5", "G91", "G1 X1 Z0.5 E1", "G1 X1 E1"]), [12.0, 0.0, 0.5, 7.0]);
        assert_eq!(position_after(&["G1 X10 E5", "G91", "G1 X1 E1", "G90", "G1 X3 E3"]), [3.0, 0.0, 0.0, 3.0]);
    }

    #[test]
    fn m83_makes_only_the_extruder_relative_until_m82() {
        assert_eq!(position_after(&["M83", "G1 X10 E1", "G1 X20 E1"]), [20.0, 0.0, 0.0, 2.0]);
        assert_eq!(position_after(&["M83", "G1 E1", "M82", "G1 E3"]), [0.0, 0.0, 0.0, 3.0]);
    }

    #[test]
    fn m82_does_not_make_the_extruder_absolute_in_g91() {
        assert_eq!(extruded(&["G1 E5", "G91", "M82", "G1 X1 E1"]), 1.0);
    }

    #[test]
    fn g92_moves_the_origin_and_not_the_toolhead() {
        assert_eq!(extruded(&["G1 E5", "G92 E0", "G1 X1 E1"]), 1.0);
        assert_eq!(position_after(&["G1 X50", "G92 X10"])[X], 50.0);
        assert_eq!(position_after(&["G1 X50", "G92 X10", "G1 X11"])[X], 51.0);
        assert_eq!(position_after(&["G1 X50 Y60 Z1 E5", "G92", "G1 X1 Y1 Z1 E1"]), [51.0, 61.0, 2.0, 6.0]);
    }

    #[test]
    fn a_restored_state_brings_back_modes_and_origin_but_not_the_position() {
        let saved = ["G1 X50 E5", "G92 X0", "SAVE_GCODE_STATE NAME=park", "G91", "G92 X7", "G1 X5"];
        let without_move = [&saved[..], &["RESTORE_GCODE_STATE NAME=park"]].concat();
        assert_eq!(position_after(&without_move)[X], 55.0);
        assert_eq!(position_after(&[&without_move[..], &["G1 X1"]].concat())[X], 51.0);
    }

    #[test]
    fn a_state_restored_with_move_brings_the_toolhead_back() {
        let saved = ["G1 X50 Y40 Z3", "SAVE_GCODE_STATE", "G1 X5 Y4 Z9 E2"];
        assert_eq!(position_after(&[&saved[..], &["RESTORE_GCODE_STATE MOVE=1"]].concat()), [50.0, 40.0, 3.0, 2.0]);
        assert_eq!(position_after(&[&saved[..], &["RESTORE_GCODE_STATE MOVE=0"]].concat()), [5.0, 4.0, 9.0, 2.0]);
    }

    #[test]
    fn a_restored_state_keeps_the_relation_of_the_extruder() {
        // Retracted by 1 in between: Klipper shifts the origin, so that the saved `E10` is where the extruder stands.
        let commands = ["G1 E10", "SAVE_GCODE_STATE", "G1 E9", "RESTORE_GCODE_STATE", "G1 X1 E11"];
        assert_eq!(extruded(&commands), 1.0);
    }

    #[test]
    fn an_unknown_state_changes_nothing() {
        let commands = ["G91", "SAVE_GCODE_STATE NAME=a", "G90", "G1 X5", "RESTORE_GCODE_STATE NAME=A", "G1 X5"];
        assert_eq!(position_after(&commands)[X], 5.0);
    }

    #[test]
    fn another_extruder_counts_from_zero() {
        let mut motion = Motion::new();
        last_path(&mut motion, &["G1 E100"]);
        motion.change_extruder();
        let path = last_path(&mut motion, &["G1 X1 E2"]).unwrap();
        assert_eq!(path.to[E] - path.from[E], 2.0);
    }

    #[test]
    fn travel_retraction_and_wipes_draw_nothing() {
        let draws = |line| last_path(&mut Motion::new(), &[line]).unwrap().draws();
        assert!(draws("G1 X1 E1"));
        assert!(draws("G1 Y1 E1"));
        for line in ["G1 X1", "G1 E1", "G1 Z1 E1", "G1 X1 E-1"] {
            assert!(!draws(line), "{line}");
        }
    }

    /// `planArc` run by hand: start 10/0, centre 0/0, radius 10; a quarter is 15.7 mm and makes 15 pieces.
    #[test]
    fn a_quarter_turns_left_with_g3_and_right_with_g2() {
        for (command, end_angle) in [("G3 X0 Y10 I-10 E3", 90f64), ("G2 X0 Y-10 I-10 E3", -90f64)] {
            let path = last_path(&mut Motion::new(), &["G1 X10", command]).unwrap();
            let points: Vec<_> = path.points().collect();
            assert_eq!(points.len(), 15, "{command}");
            assert_close(&[path.extrusion_per_segment()], &[0.2]);
            for (index, point) in points.iter().enumerate() {
                let angle = (end_angle * (index + 1) as f64 / 15.0).to_radians();
                assert_close(point, &[10.0 * angle.cos(), 10.0 * angle.sin(), 0.0]);
            }
        }
    }

    #[test]
    fn the_long_way_round_is_taken_when_the_direction_asks_for_it() {
        // Three quarters of 62.8 mm
        let path = last_path(&mut Motion::new(), &["G1 X10", "G2 X0 Y10 I-10 E1"]).unwrap();
        assert_eq!(path.points().count(), 47);
    }

    #[test]
    fn an_arc_back_to_its_start_is_a_full_circle() {
        for command in ["G2 I-10 E1", "G3 I-10 E1", "G3 X10 Y0 I-10 E1"] {
            let path = last_path(&mut Motion::new(), &["G1 X10", command]).unwrap();
            assert!(path.draws(), "{command}");
            let points: Vec<_> = path.points().collect();
            assert_eq!(points.len(), 62, "{command}");
            assert_close(&points[30], &[-10.0, 0.0, 0.0]);
            assert_eq!(points[61], [10.0, 0.0, 0.0]);
        }
    }

    /// The end lies a rounding error before the start here; Klipper makes a full circle of it.
    #[test]
    fn rounding_does_not_lose_a_full_circle() {
        let path = last_path(&mut Motion::new(), &["G1 X-40.6 Y-47.2", "G2 I33.6 J-6.7 E1"]).unwrap();
        assert_eq!(path.points().count(), 215);
    }

    #[test]
    fn an_arc_with_z_climbs_evenly() {
        let path = last_path(&mut Motion::new(), &["G1 X10 Z1", "G3 I-10 Z32 E1"]).unwrap();
        let points: Vec<_> = path.points().collect();
        // hypot(62.83, 31) = 70.06
        assert_eq!(points.len(), 70);
        assert_close(&[points[34][Z]], &[16.5]);
        assert_eq!(path.height(), 32.0);
    }

    #[test]
    fn g18_and_g19_turn_the_plane_until_g17() {
        let end = |commands: &[&str]| {
            let points: Vec<_> = last_path(&mut Motion::new(), commands).unwrap().points().collect();
            points[points.len() / 2 - 1]
        };
        // Half circles of 31.4 mm: 31 pieces, the 15th at 87.1°.
        let (sin, cos) = (15.0 * std::f64::consts::PI / 31.0).sin_cos();
        assert_close(&end(&["G18", "G3 X20 I10"]), &[10.0 - 10.0 * cos, 0.0, -10.0 * sin]);
        assert_close(&end(&["G19", "G3 Y20 J10"]), &[0.0, 10.0 - 10.0 * cos, -10.0 * sin]);
        assert_close(&end(&["G19", "G17", "G3 X20 I10"]), &[10.0 - 10.0 * cos, -10.0 * sin, 0.0]);
    }

    #[test]
    fn an_arc_starts_from_the_shifted_origin() {
        let path = last_path(&mut Motion::new(), &["G1 X110 Y50", "G92 X10 Y0", "G3 X0 Y10 I-10 E1"]).unwrap();
        assert_close(&path.points().last().unwrap(), &[100.0, 60.0, 0.0]);
        assert_close(&path.points().next().unwrap()[..1], &[100.0 + 10.0 * 6f64.to_radians().cos()]);
    }

    #[test]
    fn an_arc_extrudes_the_same_in_both_modes() {
        for mode in ["M82", "M83"] {
            let start = ["G1 X10 E7", "G92 E0", mode];
            let mut motion = Motion::new();
            last_path(&mut motion, &start);
            let path = last_path(&mut motion, &["G3 X0 Y10 I-10 E3"]).unwrap();
            assert_close(&[path.extrusion_per_segment()], &[0.2]);
            assert_eq!(motion.state.position[E], 10.0);
        }
    }

    #[test]
    fn arcs_klipper_refuses_change_nothing() {
        for commands in [&["G91", "G3 X0 Y10 I-10"][..], &["G3 X5 Y5 R5"], &["G3 X5 Y5"], &["G18", "G3 X5 J5"]] {
            assert_eq!(position_after(commands), [0.0; 4], "{commands:?}");
        }
    }

    #[test]
    fn an_endless_arc_ends() {
        let path = last_path(&mut Motion::new(), &["G3 I999999999999 E1"]).unwrap();
        assert_eq!(path.points().count(), MAX_LAYER_LINES + 1);
    }
}
