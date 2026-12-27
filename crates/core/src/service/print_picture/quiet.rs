//! Keeps the work on the picture out of the way of Klipper, which may run on the same host.

use std::time::Duration;

/// While a print runs, the worker rests after so much work.
const PORTION: Duration = Duration::from_millis(10);
/// The rest is so many times as long as the work before it: at most a quarter of the time goes into the picture.
const REST_PER_WORK: u32 = 3;

/// Says when to rest and how long.
#[derive(Debug, Default)]
pub(super) struct Pace {
    /// Not yet rested for.
    worked: Duration,
}

impl Pace {
    /// The rest due after another piece of work.
    pub(super) fn rest_after(&mut self, piece: Duration, is_printing: bool) -> Duration {
        if !is_printing {
            self.worked = Duration::ZERO;
            return Duration::ZERO;
        }
        self.worked += piece;
        // The next piece is probably as long as this one and would go beyond the portion.
        if self.worked + piece < PORTION {
            return Duration::ZERO;
        }
        std::mem::take(&mut self.worked) * REST_PER_WORK
    }

    /// Waiting for something to do is a rest as well.
    pub(super) fn waited(&mut self, duration: Duration) {
        self.worked = self.worked.saturating_sub(duration / REST_PER_WORK);
    }
}

/// Lets the calling thread, and only this one, compute when nobody else wants to.
///
/// Linux gives every thread its own policy and nice value, and 0 means the calling thread: `sched_setscheduler(2)`,
/// and `setpriority(2)`, "C library/kernel differences". `SCHED_IDLE` needs no privileges (`sched(7)`).
#[cfg(any(target_os = "linux", target_os = "android"))]
pub(super) fn step_back() {
    const LOWEST_NICE: libc::c_int = 19;
    let parameters = libc::sched_param { sched_priority: 0 };
    // SAFETY: the pointer is to a live local, which the call only reads.
    if unsafe { libc::sched_setscheduler(0, libc::SCHED_IDLE, &raw const parameters) } == 0 {
        return;
    }
    let refusal = std::io::Error::last_os_error();
    // SAFETY: plain numbers, no memory involved.
    if unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, LOWEST_NICE) } == 0 {
        log::debug!("no idle priority for the print picture ({refusal}), nice {LOWEST_NICE} instead");
    } else {
        log::debug!("the print picture is drawn at normal priority: {refusal}");
    }
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
pub(super) fn step_back() {}

#[cfg(test)]
mod tests {
    use super::*;

    const fn ms(milliseconds: u64) -> Duration {
        Duration::from_millis(milliseconds)
    }

    #[test]
    fn ten_milliseconds_of_work_are_followed_by_thirty_of_rest_while_printing() {
        assert_eq!(Pace::default().rest_after(ms(10), true), ms(30));
        assert_eq!(Pace::default().rest_after(ms(10), false), Duration::ZERO);
    }

    #[test]
    fn short_pieces_add_up_to_a_portion_of_at_most_ten_milliseconds() {
        let mut pace = Pace::default();
        assert_eq!(pace.rest_after(ms(4), true), Duration::ZERO);
        assert_eq!(pace.rest_after(ms(4), true), ms(24), "a third piece would make it twelve");
        assert_eq!(pace.rest_after(ms(4), true), Duration::ZERO, "the portion begins anew");
    }

    #[test]
    fn waiting_counts_as_rest() {
        let mut pace = Pace::default();
        pace.rest_after(ms(4), true);
        pace.waited(ms(6));
        assert_eq!(pace.rest_after(ms(5), true), ms(21));
        pace.rest_after(ms(4), true);
        pace.waited(ms(500));
        assert_eq!(pace.rest_after(ms(5), true), ms(15));
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    #[test]
    fn only_the_thread_that_steps_back_becomes_idle() {
        // SAFETY: only asks for the policy of the calling thread.
        let policy = || unsafe { libc::sched_getscheduler(0) };
        let before = policy();

        let worker = std::thread::spawn(move || {
            step_back();
            policy()
        });

        assert_eq!(worker.join().unwrap(), libc::SCHED_IDLE);
        assert_eq!(policy(), before);
        assert_ne!(before, libc::SCHED_IDLE);
    }
}
