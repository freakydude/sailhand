//! The pause between connection attempts.

use std::time::Duration;

/// The first pause after a lost connection: a restarting Moonraker is back quickly.
const FIRST_DELAY: Duration = Duration::from_secs(2);
/// The longest pause: a printer switched on again is found within this time.
const MAX_DELAY: Duration = Duration::from_secs(15);

/// Doubles after every failed attempt up to a longest one ([`MAX_DELAY`] for connecting), so a printer that stays off
/// is not asked every two seconds; starts again at [`FIRST_DELAY`] once a session got through or another printer is
/// chosen.
pub(super) struct RetryDelay {
    next: Duration,
    longest: Duration,
}

impl Default for RetryDelay {
    fn default() -> Self {
        Self::up_to(MAX_DELAY)
    }
}

impl RetryDelay {
    pub(super) fn up_to(longest: Duration) -> Self {
        Self { next: FIRST_DELAY, longest }
    }

    /// The pause before the next attempt; the one after it is longer.
    pub(super) fn take(&mut self) -> Duration {
        let delay = self.next;
        self.next = (delay * 2).min(self.longest);
        delay
    }

    pub(super) fn reset(&mut self) {
        self.next = FIRST_DELAY;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secs(delay: Duration) -> u64 {
        delay.as_secs()
    }

    #[test]
    fn the_pause_doubles_up_to_the_ceiling() {
        let mut delay = RetryDelay::default();
        let pauses: Vec<u64> = (0..6).map(|_| secs(delay.take())).collect();
        assert_eq!(pauses, [2, 4, 8, 15, 15, 15]);

        let mut delay = RetryDelay::up_to(Duration::from_secs(60));
        let pauses: Vec<u64> = (0..7).map(|_| secs(delay.take())).collect();
        assert_eq!(pauses, [2, 4, 8, 16, 32, 60, 60]);
    }

    #[test]
    fn a_reset_starts_with_the_first_pause_again() {
        let mut delay = RetryDelay::default();
        delay.take();
        delay.take();
        delay.reset();
        assert_eq!(secs(delay.take()), 2);
    }
}
