//! The commands of a lane, the same for a gate of Happy Hare and a lane of AFC: each source gets its own G-code.

use super::{filament, mmu};
use crate::commands::{Command, CommandError};
use crate::domain::heads;
use crate::domain::machine_tree::{LaneId, MachineTree};
use crate::sources::klipper::Setup;
use crate::sources::{PrinterStatus, Sources, afc};

pub(super) fn load(sources: &Sources, status: &PrinterStatus, lane: LaneId) -> Result<Vec<Command>, CommandError> {
    Ok(vec![match lane {
        LaneId::Gate(gate) => Command::MmuLoadGate { gate },
        LaneId::Bypass => Command::MmuLoadBypass,
        LaneId::Afc(name) => gcode(afc::load_lane(afc_lane(status, &name)?)),
        LaneId::Head(name) => {
            require_mounted(&sources.klipper, status, &name)?;
            return filament::load(sources, status);
        }
    }])
}

/// Happy Hare unloads the loaded filament whichever gate it came from; AFC names the lane.
pub(super) fn unload(sources: &Sources, status: &PrinterStatus, lane: LaneId) -> Result<Vec<Command>, CommandError> {
    Ok(vec![match lane {
        LaneId::Gate(_) | LaneId::Bypass => Command::MmuUnload,
        LaneId::Afc(name) => gcode(afc::unload_lane(afc_lane(status, &name)?)),
        LaneId::Head(name) => {
            require_mounted(&sources.klipper, status, &name)?;
            return filament::unload(sources, status);
        }
    }])
}

pub(super) fn eject(status: &PrinterStatus, lane: LaneId) -> Result<Vec<Command>, CommandError> {
    Ok(vec![match lane {
        LaneId::Gate(gate) => Command::MmuEject { gate: Some(gate) },
        LaneId::Bypass => return Err(CommandError::NotForBypass),
        LaneId::Afc(name) => gcode(afc::eject_lane(afc_lane(status, &name)?)),
        LaneId::Head(_) => return Err(CommandError::NotForDirectFeed),
    }])
}

pub(super) fn assign_spool(
    status: &PrinterStatus,
    lane: LaneId,
    spool_id: Option<u32>,
) -> Result<Vec<Command>, CommandError> {
    Ok(vec![match lane {
        LaneId::Gate(gate) => return mmu::assign_gate_spool(status, gate, spool_id),
        LaneId::Bypass => return Err(CommandError::NotForBypass),
        LaneId::Afc(name) => gcode(afc::assign_spool(afc_lane(status, &name)?, spool_id)),
        LaneId::Head(_) => return Err(CommandError::NotForDirectFeed),
    }])
}

/// Gives the lane the values of its spool in Spoolman again: AFC fetches the spool anew when it gets its own id once
/// more (`AFC_spool.py` `cmd_SET_SPOOL_ID` skips the check for a spool of another lane then).
pub(super) fn refresh_spool(status: &PrinterStatus, lane: LaneId) -> Result<Vec<Command>, CommandError> {
    match lane {
        LaneId::Gate(gate) => mmu::refresh_gate_spool(status, gate),
        LaneId::Bypass => Err(CommandError::NotForBypass),
        LaneId::Afc(name) => {
            let afc = status.afc.as_ref().ok_or(CommandError::NoAfc)?;
            let state = afc.lane(&name).ok_or_else(|| CommandError::UnknownLane(name.clone()))?;
            let spool_id = state.spool_id.ok_or(CommandError::NoLaneSpool)?;
            Ok(vec![gcode(afc::assign_spool(&name, Some(spool_id)))])
        }
        LaneId::Head(_) => Err(CommandError::NotForDirectFeed),
    }
}

pub(super) fn set_filament(
    status: &PrinterStatus,
    lane: LaneId,
    material: Option<String>,
    color: Option<[u8; 3]>,
) -> Result<Vec<Command>, CommandError> {
    match lane {
        LaneId::Gate(gate) => mmu::set_gate_filament(status, gate, material, color),
        LaneId::Bypass => Err(CommandError::NotForBypass),
        LaneId::Afc(name) => {
            let afc = status.afc.as_ref().ok_or(CommandError::NoAfc)?;
            let current = afc.lane(&name).ok_or_else(|| CommandError::UnknownLane(name.clone()))?;
            let material = material.as_deref().filter(|material| is_new_material(&current.material, Some(material)));
            let script = afc::set_filament(&name, material, color)?;
            Ok(if script.is_empty() { Vec::new() } else { vec![gcode(script)] })
        }
        LaneId::Head(_) => Err(CommandError::NotForDirectFeed),
    }
}

pub(super) fn set_temperature(
    status: &PrinterStatus,
    lane: LaneId,
    temperature: f64,
) -> Result<Vec<Command>, CommandError> {
    Ok(vec![match lane {
        LaneId::Gate(gate) => return mmu::set_gate_temperature(status, gate, temperature),
        LaneId::Bypass => return Err(CommandError::NotForBypass),
        LaneId::Afc(name) => gcode(afc::set_temperature(afc_lane(status, &name)?, temperature)),
        LaneId::Head(_) => return Err(CommandError::NotForDirectFeed),
    }])
}

/// Happy Hare stores materials in capitals, so `pla` is no new material for a gate with `PLA`.
pub(super) fn is_new_material(current: &str, new: Option<&str>) -> bool {
    new.is_some_and(|new| !new.eq_ignore_ascii_case(current))
}

pub(super) fn map_tool(status: &PrinterStatus, tool: usize, lane: LaneId) -> Result<Vec<Command>, CommandError> {
    Ok(vec![match lane {
        LaneId::Gate(gate) => Command::MmuMapTool { tool, gate },
        LaneId::Bypass => return Err(CommandError::NotForBypass),
        LaneId::Afc(name) => gcode(afc::map_tool(afc_lane(status, &name)?, tool)),
        LaneId::Head(_) => return Err(CommandError::NotForDirectFeed),
    }])
}

/// The tool map of the source in charge: Happy Hare while it has the say, else AFC under the name Klipper lists.
pub(super) fn reset_tool_map(setup: &Setup, status: &PrinterStatus) -> Result<Vec<Command>, CommandError> {
    if status.happy_hare().is_some() {
        return Ok(vec![Command::MmuResetToolMap]);
    }
    status.afc.as_ref().ok_or(CommandError::NoAfc)?;
    let command = crate::sources::compat::afc::reset_tool_map_command(setup).ok_or(CommandError::NoAfcResetMapping)?;
    Ok(vec![gcode(afc::reset_tool_map(command))])
}

pub(super) fn afc_reset_failure(status: &PrinterStatus) -> Result<Command, CommandError> {
    status.afc.as_ref().ok_or(CommandError::NoAfc)?;
    Ok(gcode(afc::RESET_FAILURE.to_owned()))
}

pub(super) fn afc_quiet_mode(status: &PrinterStatus, enabled: bool) -> Result<Command, CommandError> {
    status.afc.as_ref().ok_or(CommandError::NoAfc)?;
    Ok(gcode(afc::quiet_mode(enabled)))
}

/// The virtual bypass is a Klipper filament switch; AFC has no command for it.
pub(super) fn afc_bypass(status: &PrinterStatus, enabled: bool) -> Result<Command, CommandError> {
    status.afc.as_ref().ok_or(CommandError::NoAfc)?;
    Ok(Command::SetFilamentSensor { sensor: afc::VIRTUAL_BYPASS_OBJECT.to_owned(), enabled })
}

pub(super) fn afc_reset_lane(status: &PrinterStatus, name: &str) -> Result<Command, CommandError> {
    Ok(gcode(afc::reset_lane(afc_lane(status, name)?)))
}

/// The tool `T<n>` of the swappable head `name`, which its direct feed answers to (the spool of that feed is assigned
/// through it).
pub(super) fn head_tool(setup: &Setup, status: &PrinterStatus, name: &str) -> Result<usize, CommandError> {
    let rows = heads::head_rows(setup, &tree_of(status), status, &[]);
    let row = rows.iter().find(|row| row.name == name).ok_or_else(|| CommandError::UnknownHead(name.to_owned()))?;
    row.number.ok_or_else(|| CommandError::UnknownHead(name.to_owned()))
}

/// Loading and unloading work on the extruder in use, so the direct feed of a head that is not on the carriage
/// refuses them.
fn require_mounted(setup: &Setup, status: &PrinterStatus, name: &str) -> Result<(), CommandError> {
    let rows = heads::head_rows(setup, &tree_of(status), status, &[]);
    let row = rows.iter().find(|row| row.name == name).ok_or_else(|| CommandError::UnknownHead(name.to_owned()))?;
    if row.mounted { Ok(()) } else { Err(CommandError::HeadNotMounted(name.to_owned())) }
}

fn tree_of(status: &PrinterStatus) -> MachineTree {
    MachineTree::build(status)
}

/// The name of a lane AFC reports; AFC only logs an unknown lane, so it is refused here.
fn afc_lane<'a>(status: &PrinterStatus, name: &'a str) -> Result<&'a str, CommandError> {
    let afc = status.afc.as_ref().ok_or(CommandError::NoAfc)?;
    afc.lane(name).map(|_| name).ok_or_else(|| CommandError::UnknownLane(name.to_owned()))
}

fn gcode(script: String) -> Command {
    Command::RunGcode { script }
}
