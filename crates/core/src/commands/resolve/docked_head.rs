//! Extruding with a docked head of viesturz's tool changer or KTC-easy (`docs/multi-tool.md` D8): its extruder turns
//! while the head stays in its dock, then the mounted head's extruder is active again.

use crate::commands::{Command, CommandError};
use crate::sources::PrinterStatus;
use crate::sources::klipper::commands as klipper;

/// Refused in this order: no heads of the tool changer, unknown head, mounted head, changer not ready, an extruder
/// unknown, the head's extruder cold, the length above that extruder's `max_extrude_only_distance`.
pub(super) fn extrude(
    status: &PrinterStatus,
    head: &str,
    length: f64,
    speed: f64,
) -> Result<Vec<Command>, CommandError> {
    let changer = status.toolchanger.as_ref().filter(|changer| !changer.heads.is_empty());
    let changer = changer.ok_or(CommandError::NoDockedExtrude)?;
    let tool = changer.heads.iter().find(|tool| tool.name == head);
    let tool = tool.ok_or_else(|| CommandError::UnknownHead(head.to_owned()))?;
    if tool.active {
        return Err(CommandError::HeadMounted(head.to_owned()));
    }
    if !changer.is_ready() {
        return Err(CommandError::ChangerNotReady(changer.status.clone()));
    }
    let extruder = tool.extruder.as_deref().ok_or_else(|| CommandError::NoHeadExtruder(head.to_owned()))?;
    let active = status.extruder.active.as_deref().ok_or(CommandError::NoActiveExtruder)?;
    let limits = status.extruder.limits_of(extruder);
    if !limits.can_extrude {
        return Err(CommandError::ExtruderCold(extruder.to_owned()));
    }
    let limit = limits.extrude_limit();
    if length.abs() > limit {
        return Err(CommandError::ExtrudeTooLong(length.abs().to_string(), extruder.to_owned(), limit.to_string()));
    }
    let script = klipper::extrude_with(extruder, active, length, speed);
    let script = script.ok_or_else(|| CommandError::NoHeadExtruder(head.to_owned()))?;
    Ok(vec![Command::RunGcode { script }])
}
