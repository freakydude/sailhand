//! What runs out while Happy Hare holds a print (4.3 and newer): the heater of the paused extruder and Klipper's idle
//! timeout, both stated in reactor time.

use serde_json::Value;

use crate::sources::reactor_time::{Deadline, ReactorClock};

/// The two moments of an MMU pause; `None` while the timer does not run (Happy Hare reports `null`) and before 4.3,
/// which lacks the fields.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PauseTimers {
    /// When Happy Hare switches the heater of the paused extruder off (`hotend_off_time`: set to `disable_heater`
    /// seconds on an MMU pause, `null` once it fired or the MMU was unlocked; `mmu_controller.py` v4.3.0 L966,
    /// L2301-2313, L2884, L2951).
    pub heater_off: Option<Deadline>,
    /// When Klipper's idle timeout expires while the MMU is paused (`idle_timeout_time`; `null` unless the MMU is
    /// paused, `idle_timeout` is `Ready`, nothing is queued and the timer runs; `mmu_controller.py` v4.3.0 L967,
    /// L2274-2294).
    pub idle_timeout: Option<Deadline>,
}

impl PauseTimers {
    /// The timers as the newest update states them, converted with Klipper's clock.
    pub(super) fn read(mmu: &Value, clock: Option<ReactorClock>) -> Self {
        let deadline =
            |field: &str| mmu.get(field).and_then(Value::as_f64).and_then(|time| Deadline::convert(time, clock));
        Self { heater_off: deadline("hotend_off_time"), idle_timeout: deadline("idle_timeout_time") }
    }

    /// Keeps the conversions of `earlier` for the moments Happy Hare still states (see [`Deadline::settled`]).
    pub fn settled(self, earlier: &PauseTimers) -> Self {
        Self {
            heater_off: self.heater_off.map(|deadline| deadline.settled(earlier.heater_off)),
            idle_timeout: self.idle_timeout.map(|deadline| deadline.settled(earlier.idle_timeout)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::time::{Duration, Instant};

    #[test]
    fn the_timers_run_from_the_eventtime_of_the_update() {
        let now = Instant::now();
        let clock = Some(ReactorClock::new(5000.0, now));
        let mmu = json!({ "hotend_off_time": 5600.0, "idle_timeout_time": 77000.0 });

        let timers = PauseTimers::read(&mmu, clock);

        assert_eq!(timers.heater_off.map(|deadline| deadline.at), Some(now + Duration::from_secs(600)));
        assert_eq!(timers.idle_timeout.map(|deadline| deadline.at), Some(now + Duration::from_secs(72_000)));
    }

    #[test]
    fn null_and_missing_fields_and_updates_without_eventtime_run_no_timer() {
        let clock = Some(ReactorClock::new(5000.0, Instant::now()));

        assert_eq!(
            PauseTimers::read(&json!({ "hotend_off_time": null, "idle_timeout_time": null }), clock),
            PauseTimers::default()
        );
        assert_eq!(PauseTimers::read(&json!({}), clock), PauseTimers::default());
        assert_eq!(PauseTimers::read(&json!({ "hotend_off_time": 5600.0 }), None), PauseTimers::default());
    }

    #[test]
    fn a_later_update_does_not_move_a_timer_that_kept_its_moment() {
        let now = Instant::now();
        let mmu = json!({ "hotend_off_time": 5600.0, "idle_timeout_time": 77000.0 });
        let first = PauseTimers::read(&mmu, Some(ReactorClock::new(5000.0, now)));
        let later_clock = Some(ReactorClock::new(5001.0, now + Duration::from_millis(1004)));
        let moved = json!({ "hotend_off_time": 5600.0, "idle_timeout_time": 77001.0 });

        let settled = PauseTimers::read(&moved, later_clock).settled(&first);

        assert_eq!(settled.heater_off, first.heater_off);
        assert_ne!(settled.idle_timeout, first.idle_timeout);
        assert_eq!(PauseTimers::default().settled(&first), PauseTimers::default());
    }
}
