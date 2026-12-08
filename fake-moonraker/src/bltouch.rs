//! `[bltouch]`: `BLTOUCH_DEBUG` and `BLTOUCH_STORE`. Source: Klipper `klippy/extras/bltouch.py` at f7e0207 (read
//! 2026-12-07), cited as "bl l.<n>". The pin moves are not simulated; a command only costs `PIN_MOVE_SECONDS`.

/// The commands of `Commands` (bl l.18-23) in the order `sorted()` lists them (bl l.261-262).
const COMMANDS: [&str; 8] = [
    "output_mode_store",
    "pin_down",
    "pin_up",
    "reset",
    "self_test",
    "set_5V_output_mode",
    "set_OD_output_mode",
    "touch_mode",
];
/// `pin_move_time` default 0.680 s (bl l.53) plus the synchronising waits (assumed 1 s in all).
pub const PIN_MOVE_SECONDS: f64 = 1.0;

/// `BLTOUCH_DEBUG [COMMAND=]` (bl l.259-268): a missing or unknown command lists the known ones.
pub fn debug(command: Option<&str>) -> String {
    match command.filter(|command| COMMANDS.contains(command)) {
        Some(command) => format!("// Sending BLTOUCH_DEBUG COMMAND={command}"),
        None => format!("// BLTouch commands: {}", COMMANDS.join(", ")),
    }
}

/// `BLTOUCH_STORE [MODE=5V|OD]` (bl l.270-279).
pub fn store(mode: Option<&str>) -> String {
    match mode.filter(|mode| ["5V", "OD"].contains(mode)) {
        Some(mode) => format!("// Storing BLTouch output mode: {mode}"),
        None => "// BLTouch output modes: 5V, OD".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_known_command_is_sent_and_anything_else_lists_the_commands() {
        assert_eq!(debug(Some("pin_down")), "// Sending BLTOUCH_DEBUG COMMAND=pin_down");
        assert_eq!(
            debug(None),
            "// BLTouch commands: output_mode_store, pin_down, pin_up, reset, self_test, set_5V_output_mode, \
             set_OD_output_mode, touch_mode"
        );
        assert_eq!(debug(Some("PIN_DOWN")), debug(None), "the names are case-sensitive");
    }

    #[test]
    fn the_store_command_knows_two_modes() {
        assert_eq!(store(Some("OD")), "// Storing BLTouch output mode: OD");
        assert_eq!(store(Some("3V")), "// BLTouch output modes: 5V, OD");
    }
}
