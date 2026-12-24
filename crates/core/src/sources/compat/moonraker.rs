//! Moonraker forms before the newest one; see [`super`] for the rule.

use super::Switch;
use crate::moonraker::access::AccessError;

pub const SWITCHES: &[Switch] = &[Switch {
    project: "Moonraker",
    name: "a wrong key keeps the trust of the connection",
    commit: "fbfe3482c32c",
    date: "2026-09-29",
    first_tag: None,
    upstream: "commit \"authorization: revert strict API key handling\"",
}];

/// Whether a new connection may be trusted although this one is refused. `error` is the answer to an `identify`
/// without a key, after Moonraker refused the stored key. Moonraker 0.11.0 took the trust from a connection that showed
/// a wrong key (`common.py`, `authenticate`); newer ones keep it, so there a second refusal means a login is needed and
/// the new connection only confirms that.
pub fn wrong_key_may_have_cost_the_trust(error: &AccessError) -> bool {
    matches!(error, AccessError::Refused(_))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::moonraker::CallError;

    #[test]
    fn only_a_refusal_is_worth_a_new_connection() {
        assert!(wrong_key_may_have_cost_the_trust(&AccessError::Refused("Unauthorized".to_owned())));
        assert!(!wrong_key_may_have_cost_the_trust(&AccessError::Call(CallError::Closed)));
        assert!(!wrong_key_may_have_cost_the_trust(&AccessError::Call(CallError::TimedOut)));
    }
}
