//! The paper test of Klipper's `manual_probe`: the two adaptive step buttons. The step and target a button shows and
//! the distance sent with it come from the same function.
//!
//! Towards a height already tried on that side, a press goes halfway there: a bisection like Klipper's `TESTZ Z=+` /
//! `Z=-` (`cmd_TESTZ` in `manual_probe.py`), but without its 0.2 mm cap, as the move stays between heights tried. On a
//! side without a height tried, each further press in the same direction doubles the step, starting at
//! [`FIRST_STEP`]: downwards at most [`DOWN_MAX`], as nothing below is known to be clear of the bed, upwards without
//! a limit. Any other move (fixed step, Mainsail, console) starts the doubling over.

/// First step on a side without a height tried, in mm.
pub const FIRST_STEP: f64 = 0.05;
/// Largest step down while no height below was tried, in mm: Klipper's `BISECT_MAX`.
pub const DOWN_MAX: f64 = 0.2;
/// Klipper reports heights as floats; a move that arrived is within this of its target, and a shorter step does not
/// move the nozzle, in mm.
const ARRIVED_MM: f64 = 0.0005;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Up,
    Down,
}

/// What `manual_probe` reports: the height now and the nearest heights tried below and above.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Heights {
    pub z: f64,
    pub lower: Option<f64>,
    pub upper: Option<f64>,
}

impl Heights {
    /// The nearest height tried on the side of `direction`.
    fn tried(&self, direction: Direction) -> Option<f64> {
        match direction {
            Direction::Up => self.upper,
            Direction::Down => self.lower,
        }
    }
}

/// The last press: its direction and size, and where it started and should end, to notice moves made elsewhere.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Press {
    direction: Direction,
    step: f64,
    from: f64,
    to: f64,
}

/// The adaptive steps: what the next press in a direction does.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct ProbeSteps {
    /// The last press of an adaptive button, if no other move came after it.
    last: Option<Press>,
}

impl ProbeSteps {
    /// A reported height that is neither where the last press started nor where it should end means someone moved
    /// elsewhere (Mainsail, console): the doubling starts over.
    pub fn observe(&mut self, z: f64) {
        let moved_elsewhere =
            self.last.is_some_and(|press| (z - press.from).abs() > ARRIVED_MM && (z - press.to).abs() > ARRIVED_MM);
        if moved_elsewhere {
            self.reset();
        }
    }

    /// A move other than an adaptive press, or the end or start of a mode, starts the doubling over.
    pub fn reset(&mut self) {
        self.last = None;
    }

    /// The signed distance of the next press; `None` if the height tried on that side is too close for a move.
    pub fn distance(&self, heights: Heights, direction: Direction) -> Option<f64> {
        let step = match heights.tried(direction) {
            Some(tried) => (tried - heights.z).abs() / 2.0,
            None => self.doubled(direction),
        };
        let step = (step * 10_000.0).round() / 10_000.0;
        if step < ARRIVED_MM {
            return None;
        }
        Some(match direction {
            Direction::Up => step,
            Direction::Down => -step,
        })
    }

    /// Where the next press goes.
    pub fn target(&self, heights: Heights, direction: Direction) -> Option<f64> {
        self.distance(heights, direction).map(|distance| heights.z + distance)
    }

    /// Takes a press: the distance to send, remembered for the next press.
    pub fn press(&mut self, heights: Heights, direction: Direction) -> Option<f64> {
        let distance = self.distance(heights, direction)?;
        self.last = Some(Press { direction, step: distance.abs(), from: heights.z, to: heights.z + distance });
        Some(distance)
    }

    /// The step on a side without a height tried: twice the last one in the same direction, or the first step.
    fn doubled(&self, direction: Direction) -> f64 {
        let step = match self.last {
            Some(press) if press.direction == direction => press.step * 2.0,
            _ => FIRST_STEP,
        };
        match direction {
            Direction::Up => step,
            Direction::Down => step.min(DOWN_MAX),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Direction::{Down, Up};

    fn heights(z: f64, lower: Option<f64>, upper: Option<f64>) -> Heights {
        Heights { z, lower, upper }
    }

    fn open() -> Heights {
        heights(5.0, None, None)
    }

    /// Presses in a row on a side without a height tried, each from where the last one ended.
    fn presses(steps: &mut ProbeSteps, direction: Direction, count: usize) -> Vec<f64> {
        let mut z = 5.0;
        (0..count)
            .filter_map(|_| {
                let distance = steps.press(heights(z, None, None), direction)?;
                z += distance;
                Some(distance)
            })
            .collect()
    }

    #[test]
    fn up_doubles_without_a_limit() {
        let mut steps = ProbeSteps::default();
        assert_eq!(presses(&mut steps, Up, 6), [0.05, 0.1, 0.2, 0.4, 0.8, 1.6]);
    }

    #[test]
    fn down_doubles_up_to_the_cap() {
        let mut steps = ProbeSteps::default();
        assert_eq!(presses(&mut steps, Down, 5), [-0.05, -0.1, -0.2, -0.2, -0.2]);
    }

    #[test]
    fn the_button_shows_the_step_the_next_press_takes() {
        let mut steps = ProbeSteps::default();
        assert_eq!(steps.target(open(), Up), Some(5.05));
        steps.press(open(), Up);
        assert_eq!(steps.distance(heights(5.05, None, None), Up), Some(0.1));
        assert_eq!(steps.target(heights(5.05, None, None), Down), Some(5.0));
    }

    #[test]
    fn a_direction_change_starts_the_doubling_over() {
        let mut steps = ProbeSteps::default();
        presses(&mut steps, Up, 3);
        assert_eq!(presses(&mut steps, Down, 1), [-0.05]);
    }

    #[test]
    fn any_other_move_starts_the_doubling_over() {
        let mut steps = ProbeSteps::default();
        steps.press(open(), Up);
        steps.reset();
        assert_eq!(steps.press(open(), Up), Some(0.05));
    }

    #[test]
    fn a_move_made_elsewhere_starts_the_doubling_over() {
        let mut steps = ProbeSteps::default();
        steps.press(open(), Down);
        steps.observe(4.95);
        assert_eq!(steps.distance(heights(4.95, None, Some(5.0)), Up), Some(0.025));
        steps.observe(4.4);
        assert_eq!(steps.press(heights(4.4, None, Some(5.0)), Down), Some(-0.05));
    }

    #[test]
    fn towards_a_height_tried_a_press_goes_halfway_without_a_cap() {
        let steps = ProbeSteps::default();
        assert_eq!(steps.distance(heights(1.0, None, Some(2.0)), Up), Some(0.5));
        assert_eq!(steps.distance(heights(1.0, Some(0.0), None), Down), Some(-0.5));
        assert_eq!(steps.distance(heights(0.0, None, Some(10.0)), Up), Some(5.0));
        assert_eq!(steps.target(heights(1.0, None, Some(2.0)), Up), Some(1.5));
    }

    #[test]
    fn after_a_turn_each_press_halves_the_gap_again() {
        // 0.8 loose, down to 0.4 tight, up halfway to 0.6, still tight: up again goes to 0.7, not past 0.8.
        let mut steps = ProbeSteps::default();
        assert_eq!(steps.press(heights(0.6, Some(0.4), Some(0.8)), Up), Some(0.1));
        assert_eq!(steps.press(heights(0.7, Some(0.6), Some(0.8)), Up), Some(0.05));
    }

    #[test]
    fn a_height_tried_too_close_for_a_move_turns_the_button_off() {
        let steps = ProbeSteps::default();
        assert_eq!(steps.distance(heights(1.0, None, Some(1.0008)), Up), None);
        assert_eq!(steps.distance(heights(1.0, None, Some(1.001)), Up), Some(0.0005));
    }

    #[test]
    fn the_drift_calibration_example_needs_eight_presses() {
        // Start at 1.0, the paper drags at 0.10: loose above, tight below.
        let paper = 0.10;
        let mut steps = ProbeSteps::default();
        let mut tried: Vec<f64> = Vec::new();
        let mut z: f64 = 1.0;
        let mut deepest = z;
        let mut count = 0;
        while (z - paper).abs() > 1e-6 {
            let lower = tried.iter().copied().filter(|height| *height < z - 1e-9).reduce(f64::max);
            let upper = tried.iter().copied().filter(|height| *height > z + 1e-9).reduce(f64::min);
            let direction = if z > paper { Down } else { Up };
            let distance = steps.press(heights(z, lower, upper), direction).expect("a step");
            tried.push(z);
            z = ((z + distance) * 10_000.0).round() / 10_000.0;
            deepest = deepest.min(z);
            count += 1;
        }
        assert_eq!(count, 8);
        assert!(paper - deepest <= 0.05 + 1e-9);
    }
}
