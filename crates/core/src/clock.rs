//! Wall-clock time since 1970 (Unix time), the time base of Moonraker's and Klipper's timestamps.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The time since 1970; zero for a clock set before it.
pub fn since_epoch() -> Duration {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default()
}

/// Seconds since 1970 with their fraction.
pub fn unix_seconds() -> f64 {
    since_epoch().as_secs_f64()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seconds_and_duration_tell_the_same_time() {
        let (before, seconds, after) = (since_epoch(), unix_seconds(), since_epoch());
        assert!(before.as_secs_f64() <= seconds && seconds <= after.as_secs_f64());
    }
}
