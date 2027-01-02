//! AFC (AFC-Klipper-Add-On at dd4adc8, main 2026-12-05) commands: `AFC.py` L497-498 (`TOOL_UNLOAD`, `CHANGE_TOOL`), L427-428
//! (`LANE_UNLOAD`, `TOOL_LOAD`, registered per lane), `AFC_spool.py` L155-164 (`SET_COLOR`, `SET_MATERIAL`,
//! `SET_SPOOL_ID`, `SET_MAP`, `AFC_SET_SPOOL_TEMP`, registered per lane); the map and service commands
//! `AFC_RESET_MAPPING` (`AFC_spool.py` L138), `RESET_FAILURE` (`AFC_error.py` L74), `AFC_QUIET_MODE` (`AFC.py` L360),
//! `AFC_LANE_RESET` (`AFC_functions.py` L280), `AFC_UNSELECT_TOOL` (`AFC_Toolchanger.py` L52) and `PREP`
//! (`AFC_prep.py` L41); the test hooks `FAKE_AFC_ERROR` and `FAKE_AFC_INSERT`. The old name `RESET_AFC_MAPPING` is gone since 2026-08-15 and,
//! like every unknown command, is ignored.

use super::*;

/// `LANE_MOVE`, whose parameter errors quote the whole line.
pub(super) fn parse_with_line(line: &str, name: &str, args: &[&str]) -> Option<Command> {
    let text = |key: &str| named_text(args, key);
    (name == "LANE_MOVE").then(|| {
        Command::Afc(AfcCommand::LaneMove {
            line: line.to_owned(),
            lane: text("LANE"),
            distance: text("DISTANCE"),
            force: text("FORCE"),
        })
    })
}

/// Parses `name` if it belongs to this group. A missing parameter is not an error here: a printer without AFC ignores
/// the command, and AFC reports what it misses.
pub(super) fn parse(name: &str, args: &[&str]) -> Result<Option<Command>, CommandError> {
    let lane = named_text(args, "LANE");
    let command = match name {
        "CHANGE_TOOL" => AfcCommand::ChangeTool { lane },
        "TOOL_LOAD" => AfcCommand::ToolLoad { lane },
        "TOOL_UNLOAD" => AfcCommand::ToolUnload { lane },
        "LANE_UNLOAD" => AfcCommand::LaneUnload { lane },
        "SET_SPOOL_ID" => AfcCommand::SetSpoolId { lane, spool_id: named_text(args, "SPOOL_ID") },
        "SET_COLOR" => AfcCommand::SetColor { lane, color: named_text(args, "COLOR") },
        "SET_MATERIAL" => AfcCommand::SetMaterial { lane, material: named_text(args, "MATERIAL") },
        "AFC_SET_SPOOL_TEMP" => AfcCommand::SetSpoolTemp { lane, extruder_temp: named_text(args, "EXTRUDER_TEMP") },
        "SET_MAP" => AfcCommand::SetMap { lane, map: named_text(args, "MAP") },
        "AFC_RESET_MAPPING" => AfcCommand::ResetMapping { runout: named_text(args, "RUNOUT") },
        "PREP" => AfcCommand::Prep,
        "RESET_FAILURE" => AfcCommand::ResetFailure,
        "AFC_QUIET_MODE" => AfcCommand::QuietMode { enabled: named_index(args, "ENABLE")?.map(|value| value != 0) },
        "AFC_LANE_RESET" => AfcCommand::LaneReset { lane },
        "AFC_UNSELECT_TOOL" => AfcCommand::UnselectTool,
        "FAKE_AFC_ERROR" => AfcCommand::FakeError { lane },
        "FAKE_AFC_INSERT" => AfcCommand::FakeInsert { lane },
        _ => return Ok(None),
    };
    Ok(Some(Command::Afc(command)))
}
