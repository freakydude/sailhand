//! Turns the intents of [`Command`] into the commands a printer needs, area by area.

mod calibration;
mod docked_head;
mod filament;
mod heating;
mod lanes;
mod layer_pause;
mod lighting;
mod mmu;
mod motion;

use super::{Command, CommandError};
use crate::domain::heads;
use crate::domain::machine_tree::LaneId;
use crate::sources::{PrinterStatus, Sources, afc, tool_macros};

impl Command {
    /// Turns an intent into the commands this printer needs; every other command stays as it is. `status` shows the
    /// heater targets including those sent but not yet reported, so steps build on each other.
    pub fn resolve(self, sources: &Sources, status: &PrinterStatus) -> Result<Vec<Command>, CommandError> {
        let setup = &sources.klipper;
        let mode = status.calibration.mode.as_ref();
        let commands = match self {
            Self::Jog { axis, distance } => motion::jog(setup, status, axis, distance),
            Self::MoveTo { axis, position } => motion::move_to(setup, status, axis, position),
            Self::Drive { deflection, max_speed } => motion::drive(setup, status, deflection, max_speed),
            Self::Level => calibration::level(setup)?,
            Self::ApplyZOffset => calibration::apply_z_offset(setup),
            Self::CalibrateZ => calibration::calibrate_z(setup)?,
            Self::CalibrateEddyDriveCurrent => calibration::eddy_drive_current(setup)?,
            Self::MoveToBedCentre { over } => calibration::move_to_bed_centre(setup, status, over)?,
            Self::TestZ { .. } | Self::ScrewAdjusted | Self::AcceptCalibration | Self::AbortCalibration => {
                calibration::within_mode(self, mode)
            }
            Self::SetHeaterTarget { heater, target } => vec![heating::target(&heater, target)],
            Self::ApplyPreset { extruder, bed } => heating::preset(status, extruder, bed),
            Self::CoolDown => heating::cool_down(status),
            Self::StepHeater { heater, step } => heating::step(status, &heater, step)?,
            Self::PidCalibrate { heater, target } => heating::pid_calibrate(status, heater, target)?,
            Self::StepTuning { key, direction } => heating::step_tuning(status, key, direction)?,
            Self::ResetTuning { key } => heating::reset_tuning(setup, status, key)?,
            Self::SetLight { led, level } => vec![lighting::light(setup, status, &led, level)],
            Self::ToggleLight { light } => lighting::toggle(sources, status, &light)?,
            Self::LoadFilament => filament::load(sources, status)?,
            Self::UnloadFilament => filament::unload(sources, status)?,
            Self::ExtrudeDockedHead { head, length, speed } => docked_head::extrude(status, &head, length, speed)?,
            Self::DropHead => {
                let script = heads::drop_command(setup, status).ok_or(CommandError::NoDropCommand)?;
                vec![Self::RunGcode { script: script.to_owned() }]
            }
            Self::PauseAtLayer { layer } => layer_pause::pause_at(sources, status, layer)?,
            Self::ClearLayerPause => layer_pause::clear(sources)?,
            Self::SetGateFilament { gate, material, color } => mmu::set_gate_filament(status, gate, material, color)?,
            Self::SetEndlessSpoolGroup { gate, group } => mmu::set_endless_spool_group(status, gate, group)?,
            Self::LoadLane { lane } => lanes::load(sources, status, lane)?,
            Self::UnloadLane { lane } => lanes::unload(sources, status, lane)?,
            Self::EjectLane { lane } => lanes::eject(status, lane)?,
            Self::AssignGateSpool { gate, spool_id } => mmu::assign_gate_spool(status, gate, spool_id)?,
            Self::AssignLaneSpool { lane: LaneId::Head(name), spool_id } => {
                assign_tool_spool(sources, status, lanes::head_tool(setup, status, &name)?, spool_id)?
            }
            Self::AssignLaneSpool { lane, spool_id } => lanes::assign_spool(status, lane, spool_id)?,
            Self::RefreshLaneSpool { lane } => lanes::refresh_spool(status, lane)?,
            Self::SetLaneFilament { lane, material, color } => lanes::set_filament(status, lane, material, color)?,
            Self::SetLaneTemperature { lane, temperature } => lanes::set_temperature(status, lane, temperature)?,
            Self::MapToolToLane { tool, lane } => lanes::map_tool(status, tool, lane)?,
            Self::ResetToolMap => lanes::reset_tool_map(setup, status)?,
            Self::AfcQuietMode { enabled } => vec![lanes::afc_quiet_mode(status, enabled)?],
            Self::AfcBypass { enabled } => vec![lanes::afc_bypass(status, enabled)?],
            Self::AfcResetFailure => vec![lanes::afc_reset_failure(status)?],
            Self::AfcResetLane { lane } => vec![lanes::afc_reset_lane(status, &lane)?],
            Self::AssignToolSpool { tool, spool_id } => assign_tool_spool(sources, status, tool, spool_id)?,
            Self::RunGcode { script } => match script.trim() {
                "" => Vec::new(),
                trimmed => vec![Self::RunGcode { script: trimmed.to_owned() }],
            },
            other => vec![other],
        };
        Ok(commands)
    }
}

/// `spool_id` goes into the AFC lane mapped to the tool, else into the tool macro under the name Klipper reports, so
/// `SET_GCODE_VARIABLE` finds it. A tool macro whose `active` is true also gets the spool booked on, as Fluidd does.
fn assign_tool_spool(
    sources: &Sources,
    status: &PrinterStatus,
    tool: usize,
    spool_id: Option<u32>,
) -> Result<Vec<Command>, CommandError> {
    let afc_lane = status.afc.as_ref().and_then(|afc| afc.lane_of_tool(tool));
    if let Some(lane) = afc_lane {
        return Ok(vec![Command::RunGcode { script: afc::assign_spool(&lane.name, spool_id) }]);
    }
    let declared = status.tool_spools.iter().find(|spool| spool.tool == tool);
    let declared = declared.ok_or(CommandError::NoToolSpoolVariable(tool))?;
    let script = tool_macros::assign_spool(&declared.macro_name, spool_id, sources.klipper.save_variables);
    let mut commands = vec![Command::RunGcode { script }];
    if declared.active {
        commands.push(Command::SetActiveSpool { spool_id });
    }
    Ok(commands)
}
