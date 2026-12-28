//! Keeps the work on the picture out of the way of Klipper, which may run on the same host.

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
