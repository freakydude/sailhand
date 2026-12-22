//! Klipper's reactor time and this machine's clock.
//!
//! Klipper and its plugins state some moments in reactor time, the monotonic clock of the printer host in seconds.
//! Every status update carries the `eventtime` Klipper took it at (Moonraker `common.py` L469-476 at 73e8d79:
//! `notify_status_update` sends `[status, eventtime]`; the subscription's answer has `eventtime` beside `status`), so a
//! moment lies as far after the arrival of an update as it lies after its `eventtime` (Happy Hare
//! `unit/mmu_environment_manager.py` v4.3.0 L456-457: "remaining = end_time - eventtime").

use std::time::{Duration, Instant};

/// When an update Klipper took at `eventtime` arrived here.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReactorClock {
    eventtime: f64,
    received: Instant,
}

impl ReactorClock {
    pub fn new(eventtime: f64, received: Instant) -> Self {
        Self { eventtime, received }
    }

    /// The reactor moment `reactor_time` on this machine's clock.
    pub fn local(&self, reactor_time: f64) -> Instant {
        let ahead = reactor_time - self.eventtime;
        let span = Duration::try_from_secs_f64(ahead.abs()).unwrap_or(Duration::ZERO);
        let moved = if ahead >= 0.0 { self.received.checked_add(span) } else { self.received.checked_sub(span) };
        moved.unwrap_or(self.received)
    }
}

/// A moment a source states in reactor time, and the same moment on this machine's clock.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Deadline {
    /// As the source states it, in seconds of reactor time.
    pub reactor_time: f64,
    pub at: Instant,
}

impl Deadline {
    /// `reactor_time` converted with `clock`; `None` without a clock (no update carried an `eventtime` yet).
    pub fn convert(reactor_time: f64, clock: Option<ReactorClock>) -> Option<Self> {
        clock.map(|clock| Self { reactor_time, at: clock.local(reactor_time) })
    }

    /// The time left at `now`; zero once it has passed.
    pub fn remaining(&self, now: Instant) -> Duration {
        self.at.saturating_duration_since(now)
    }

    /// The conversion of `earlier` while the source still states the same moment: converted once, it does not move
    /// with the transit time of every later update.
    pub fn settled(self, earlier: Option<Deadline>) -> Self {
        match earlier {
            Some(earlier) if earlier.reactor_time == self.reactor_time => earlier,
            _ => self,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_moment_lies_as_far_after_the_arrival_as_after_the_eventtime() {
        let received = Instant::now();
        let clock = ReactorClock::new(1000.0, received);

        assert_eq!(clock.local(1600.0), received + Duration::from_secs(600));
        assert_eq!(clock.local(1000.0), received);
    }

    #[test]
    fn a_moment_before_the_eventtime_lies_before_the_arrival() {
        let received = Instant::now() + Duration::from_secs(60);
        let clock = ReactorClock::new(1000.0, received);

        assert_eq!(clock.local(990.0), received - Duration::from_secs(10));
    }

    #[test]
    fn without_a_clock_nothing_is_converted() {
        assert_eq!(Deadline::convert(1600.0, None), None);
    }

    #[test]
    fn the_time_left_ends_at_zero() {
        let now = Instant::now();
        let deadline = Deadline::convert(1030.0, Some(ReactorClock::new(1000.0, now))).expect("a clock is given");

        assert_eq!(deadline.remaining(now), Duration::from_secs(30));
        assert_eq!(deadline.remaining(now + Duration::from_secs(45)), Duration::ZERO);
    }

    #[test]
    fn the_same_moment_keeps_its_first_conversion() {
        let now = Instant::now();
        let first = Deadline::convert(1600.0, Some(ReactorClock::new(1000.0, now))).expect("a clock is given");
        let later_clock = ReactorClock::new(1001.0, now + Duration::from_millis(1003));
        let again = Deadline::convert(1600.0, Some(later_clock)).expect("a clock is given");
        let moved = Deadline::convert(1700.0, Some(later_clock)).expect("a clock is given");

        assert_eq!(again.settled(Some(first)), first);
        assert_eq!(moved.settled(Some(first)), moved);
        assert_eq!(again.settled(None), again);
    }
}
