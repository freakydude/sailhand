use super::*;
use crate::sources::klipper::tuning::TuningKey;
use crate::sources::klipper::{Axis, CalibrationMode, CentreOf, EddyTap, Motion, PrintJob, WhiteChannel};
use crate::sources::{PrinterStatus, Sources};
use serde_json::json;
use std::assert_matches;

fn motion_at(position: [f64; 4]) -> Motion {
    Motion {
        position,
        axis_minimum: [0.0, 0.0, -2.0, 0.0],
        axis_maximum: [300.0, 300.0, 250.0, 0.0],
        ..Motion::default()
    }
}

fn script(command: Command) -> String {
    let call = command.to_call().unwrap();
    assert_eq!(call.method, "printer.gcode.script");
    call.params.unwrap()["script"].as_str().unwrap().to_owned()
}

#[test]
fn each_command_reaches_its_source() {
    let method = |command: Command| command.to_call().unwrap().method;

    assert_eq!(script(Command::MmuEject { gate: Some(1) }), "MMU_EJECT GATE=1");
    assert_eq!(script(Command::MmuCheckGates { gates: mmu::Gates::All }), "MMU_CHECK_GATE ALL=1");
    assert_eq!(
        script(Command::SetLedEffect { effect: "rainbow".into(), on: false }),
        "SET_LED_EFFECT EFFECT=rainbow STOP=1"
    );
    assert_eq!(script(Command::RunMacro { name: "PARK".into() }), "PARK");
    assert_eq!(
        script(Command::SetFilamentSensor { sensor: "filament_switch_sensor runout".into(), enabled: false }),
        "SET_FILAMENT_SENSOR SENSOR=runout ENABLE=0"
    );
    assert_eq!(method(Command::StartPrint { filename: "a.gcode".into() }), "printer.print.start");
    assert_eq!(method(Command::DeleteFile { path: "a.gcode".into() }), "server.files.delete_file");
    assert_eq!(method(Command::SetActiveSpool { spool_id: None }), "server.spoolman.post_spool_id");
    assert_eq!(
        method(Command::SetPowerDevice { device: "printer".into(), on: true }),
        "machine.device_power.post_device"
    );
    assert_eq!(method(Command::RebootHost), "machine.reboot");
    assert_eq!(method(Command::Upgrade { name: "klipper".into() }), "machine.update.upgrade");
    assert_eq!(method(Command::UpgradeAll), "machine.update.upgrade");
}

#[test]
fn an_ended_print_is_cleared_but_never_a_running_one() {
    use crate::sources::klipper::{KlippyState, PrintState};
    let refusal = |state| {
        let mut status = PrinterStatus { klippy_state: KlippyState::Ready, ..PrinterStatus::default() };
        status.job.state = state;
        Command::ClearPrint.refusal_during_print(&status)
    };

    for state in [PrintState::Standby, PrintState::Complete, PrintState::Cancelled, PrintState::Error] {
        assert_eq!(refusal(state), None, "{state:?}");
    }
    for state in [PrintState::Printing, PrintState::Paused] {
        assert_eq!(refusal(state), Some(CommandError::PrintRunning), "{state:?}");
    }
    assert!(Command::ClearPrint.interrupts_print());
    assert_eq!(script(Command::ClearPrint), "SDCARD_RESET_FILE");
}

#[test]
fn commands_without_effect_are_not_sent() {
    assert_eq!(Command::ExcludeObject { name: "Part 2".into() }.to_call(), None);
    assert_eq!(Command::SetFilamentSensor { sensor: "runout".into(), enabled: true }.to_call(), None);
    assert_eq!(Command::SetFanSpeed { fan: "heater_fan hotend".into(), speed: 1.0 }.to_call(), None);
}

#[test]
fn moves_resolve_to_gcode_coordinates_and_build_on_each_other() {
    let mut status = PrinterStatus { motion: motion_at([10.0, 10.0, 5.07, 0.0]), ..PrinterStatus::default() };
    status.motion.gcode_position = [10.0, 10.0, 5.0, 0.0];
    let sources = Sources::default();
    let resolved = |command: Command, status: &PrinterStatus| {
        command.resolve(&sources, status).unwrap().into_iter().map(script).collect::<Vec<_>>()
    };
    let moved = |axes: &str, feed: u32| {
        format!("SAVE_GCODE_STATE NAME=sailhand_move\nG90\nG1 {axes} F{feed}\nRESTORE_GCODE_STATE NAME=sailhand_move")
    };
    assert_eq!(resolved(Command::Jog { axis: Axis::Z, distance: 0.1 }, &status), [moved("Z5.1", 600)]);
    assert_eq!(resolved(Command::MoveTo { axis: Axis::X, position: 42.0 }, &status), [moved("X42", 6000)]);
    let mut at_minimum = status.clone();
    at_minimum.motion.position[0] = 0.0;
    assert!(resolved(Command::Jog { axis: Axis::X, distance: -1.0 }, &at_minimum).is_empty());
    assert!(Command::Drive { deflection: [0.0; 3], max_speed: 50.0 }.resolve(&sources, &status).unwrap().is_empty());
    assert!(Command::Drive { deflection: [1.0, 0.0, 0.0], max_speed: 50.0 }.moves_machine());
    assert!(!Command::MoveTo { axis: Axis::Z, position: 1.0 }.loses_print_position());
}

fn printer(objects: &[&str]) -> Sources {
    let objects: Vec<String> = objects.iter().map(|name| (*name).to_owned()).collect();
    Sources::detect(&objects, Default::default())
}

fn status_with_targets(targets: &[(&str, f64)]) -> PrinterStatus {
    PrinterStatus {
        heaters: targets
            .iter()
            .map(|(object, target)| crate::sources::klipper::Heater {
                object: (*object).to_owned(),
                target: *target,
                min_temp: 10.0,
                ..crate::sources::klipper::Heater::default()
            })
            .collect(),
        ..PrinterStatus::default()
    }
}

fn resolved(command: Command, objects: &[&str]) -> Result<Vec<Command>, CommandError> {
    command.resolve(&printer(objects), &PrinterStatus::default())
}

fn set(heater: &str, target: f64) -> Command {
    Command::SetHeaterTarget { heater: heater.into(), target }
}

#[test]
fn leveling_uses_quad_gantry_level_before_z_tilt() {
    assert_eq!(resolved(Command::Level, &["quad_gantry_level", "z_tilt"]), Ok(vec![Command::QuadGantryLevel]));
    assert_eq!(resolved(Command::Level, &["z_tilt"]), Ok(vec![Command::ZTiltAdjust]));
    assert!(resolved(Command::Level, &["extruder"]).is_err());
}

#[test]
fn layer_pauses_call_mainsails_macros_with_documented_parameters_only() {
    let both = ["gcode_macro SET_PAUSE_NEXT_LAYER", "gcode_macro SET_PAUSE_AT_LAYER"];
    let gcode = |script: &str| Command::RunGcode { script: script.into() };
    let at_layer_10 =
        PrinterStatus { job: PrintJob { current_layer: Some(10), ..PrintJob::default() }, ..PrinterStatus::default() };
    let pause_at =
        |layer: u32, objects: &[&str]| Command::PauseAtLayer { layer }.resolve(&printer(objects), &at_layer_10);

    assert_eq!(pause_at(11, &both), Ok(vec![gcode("SET_PAUSE_NEXT_LAYER ENABLE=1")]));
    assert_eq!(pause_at(42, &both), Ok(vec![gcode("SET_PAUSE_AT_LAYER ENABLE=1 LAYER=42")]));
    assert!(pause_at(42, &["gcode_macro SET_PAUSE_NEXT_LAYER"]).is_err());
    assert_eq!(pause_at(10, &both), Err(CommandError::LayerPassed(10)));
    assert!(resolved(Command::PauseAtLayer { layer: 42 }, &both).is_err());
    assert_eq!(
        resolved(Command::ClearLayerPause, &both),
        Ok(vec![gcode("SET_PAUSE_NEXT_LAYER ENABLE=0"), gcode("SET_PAUSE_AT_LAYER ENABLE=0")])
    );
    assert_eq!(
        resolved(Command::ClearLayerPause, &["gcode_macro SET_PAUSE_AT_LAYER"]),
        Ok(vec![gcode("SET_PAUSE_AT_LAYER ENABLE=0")])
    );
    assert!(resolved(Command::ClearLayerPause, &["extruder"]).is_err());
}

#[test]
fn the_z_offset_goes_to_the_probe_if_there_is_one() {
    assert_eq!(resolved(Command::ApplyZOffset, &["probe"]), Ok(vec![Command::ApplyZOffsetToProbe]));
    assert_eq!(resolved(Command::ApplyZOffset, &["extruder"]), Ok(vec![Command::ApplyZOffsetToEndstop]));
    assert_eq!(script(Command::ApplyZOffsetToProbe), "Z_OFFSET_APPLY_PROBE");
    assert_eq!(script(Command::ApplyZOffsetToEndstop), "Z_OFFSET_APPLY_ENDSTOP");
    assert_eq!(script(Command::ApplyZOffsetToTap), "Z_OFFSET_APPLY_PROBE METHOD=tap");
}

#[test]
fn beside_a_z_endstop_an_eddy_probe_leaves_the_z_height_to_the_endstop() {
    let mut sources = printer(&["probe", "probe_eddy_current eddy"]);
    let status = PrinterStatus::default();
    assert_eq!(Command::ApplyZOffset.resolve(&sources, &status), Ok(vec![Command::ApplyZOffsetToProbe]));
    sources.klipper.calibration.z_endstop = true;
    assert_eq!(Command::ApplyZOffset.resolve(&sources, &status), Ok(vec![Command::ApplyZOffsetToEndstop]));
    assert_eq!(Command::CalibrateZ.resolve(&sources, &status), Ok(vec![Command::ZEndstopCalibrate]));
}

#[test]
fn the_z_height_is_calibrated_at_the_probe_else_at_the_endstop() {
    assert_eq!(resolved(Command::CalibrateZ, &["probe"]), Ok(vec![Command::ProbeCalibrate]));
    assert!(resolved(Command::CalibrateZ, &["extruder"]).is_err());
    let mut sources = printer(&["extruder"]);
    sources.klipper.calibration.z_endstop = true;
    let resolved = Command::CalibrateZ.resolve(&sources, &PrinterStatus::default());
    assert_eq!(resolved, Ok(vec![Command::ZEndstopCalibrate]));
    assert_eq!(script(Command::ZEndstopCalibrate), "Z_ENDSTOP_CALIBRATE");
}

#[test]
fn an_eddy_probe_has_no_probe_calibrate_but_its_own_command() {
    let calibrate = resolved(Command::CalibrateZ, &["probe", "probe_eddy_current eddy"]);
    assert_eq!(calibrate, Ok(vec![Command::EddyCalibrate { chip: "eddy".into() }]));
    assert_eq!(script(Command::EddyCalibrate { chip: "eddy".into() }), "PROBE_EDDY_CURRENT_CALIBRATE CHIP=eddy");
    let drive = resolved(Command::CalibrateEddyDriveCurrent, &["probe", "probe_eddy_current eddy"]);
    assert_eq!(drive, Ok(vec![Command::EddyDriveCurrent { chip: "eddy".into() }]));
    assert_eq!(script(Command::EddyDriveCurrent { chip: "eddy".into() }), "LDC_CALIBRATE_DRIVE_CURRENT CHIP=eddy");
    assert_eq!(resolved(Command::CalibrateEddyDriveCurrent, &["probe"]), Err(CommandError::NoEddyProbe));
    assert_eq!(
        script(Command::EddyTapCalibrate { step: EddyTap::Guess }),
        "PROBE_EDDY_CURRENT_TAP_CALIBRATE TAP=guess"
    );
    // The paper test of the other probes stays as it was.
    assert_eq!(resolved(Command::CalibrateZ, &["probe", "bltouch"]), Ok(vec![Command::ProbeCalibrate]));
}

#[test]
fn the_toolhead_moves_over_the_bed_centre_by_nozzle_or_sensor() {
    let mut status = PrinterStatus { motion: motion_at([10.0, 10.0, 5.0, 0.0]), ..PrinterStatus::default() };
    // A G-code offset of X +2, Y -3: the centre lies where the toolhead stands, G1 takes G-code coordinates.
    status.motion.gcode_position = [8.0, 13.0, 5.0, 0.0];
    status.calibration.eddy =
        Some(crate::sources::klipper::EddyProbe { name: "eddy".into(), offset: [-21.0, 4.5], ..Default::default() });
    let sources = printer(&["probe_eddy_current eddy"]);
    let go = |over| {
        let commands = Command::MoveToBedCentre { over }.resolve(&sources, &status).unwrap();
        assert_eq!(commands.len(), 1);
        script(commands.into_iter().next().unwrap())
    };
    let moved = "SAVE_GCODE_STATE NAME=sailhand_move\nG90\nG1 X148 Y153 F6000\nRESTORE_GCODE_STATE NAME=sailhand_move";
    assert_eq!(go(CentreOf::Nozzle), moved);
    assert!(go(CentreOf::Sensor).contains("G1 X169 Y148.5 F6000"));
    let mut without_eddy = status.clone();
    without_eddy.calibration.eddy = None;
    let sensor = Command::MoveToBedCentre { over: CentreOf::Sensor }.resolve(&sources, &without_eddy);
    assert_eq!(sensor, Err(CommandError::NoEddyProbe));
    let nozzle = Command::MoveToBedCentre { over: CentreOf::Nozzle }.resolve(&sources, &without_eddy).unwrap();
    assert_eq!(script(nozzle.into_iter().next().unwrap()), moved, "any probe's offset step centres the nozzle");
    assert!(Command::MoveToBedCentre { over: CentreOf::Sensor }.moves_machine());
    assert!(Command::MoveToBedCentre { over: CentreOf::Sensor }.loses_print_position());
}

#[test]
fn the_eddy_steps_are_refused_during_a_print_like_the_other_calibrations() {
    for command in [
        Command::EddyCalibrate { chip: "eddy".into() },
        Command::EddyDriveCurrent { chip: "eddy".into() },
        Command::EddyTapCalibrate { step: EddyTap::Verify },
        Command::CalibrateEddyDriveCurrent,
    ] {
        assert!(command.loses_print_position() && command.moves_machine(), "{command:?}");
    }
}

#[test]
fn mode_commands_reach_klipper_only_while_it_waits() {
    let in_mode = |mode: Option<CalibrationMode>, command: Command| {
        let mut status = PrinterStatus::default();
        status.calibration.mode = mode;
        command.resolve(&printer(&["probe"]), &status).map(|commands| commands.len())
    };
    let probing = || Some(CalibrationMode::ManualProbe { z: 1.0, lower: None, upper: None });
    let screws =
        || Some(CalibrationMode::BedScrews { screw: "front left".into(), fine: false, accepted: 0, screws: 4 });
    let test_z = || Command::TestZ { step: TestZ::By(0.1) };

    assert_eq!(in_mode(probing(), test_z()), Ok(1));
    assert_eq!(in_mode(screws(), test_z()), Ok(0));
    assert_eq!(in_mode(screws(), Command::ScrewAdjusted), Ok(1));
    assert_eq!(in_mode(probing(), Command::ScrewAdjusted), Ok(0));
    assert_eq!(in_mode(probing(), Command::AbortCalibration), Ok(1));
    assert_eq!(in_mode(None, Command::AbortCalibration), Ok(0));
    assert_eq!(in_mode(None, Command::AcceptCalibration), Ok(0));
    assert_eq!(script(Command::AbortCalibration), "ABORT");
}

#[test]
fn a_preset_heats_the_bed_only_if_there_is_one() {
    let preset = Command::ApplyPreset { extruder: 210.0, bed: 60.0 };

    let with_bed = status_with_targets(&[("extruder", 0.0), ("heater_bed", 0.0)]);
    let without_bed = status_with_targets(&[("extruder", 0.0)]);

    assert_eq!(
        preset.clone().resolve(&printer(&[]), &with_bed),
        Ok(vec![set("extruder", 210.0), set("heater_bed", 60.0)])
    );
    assert_eq!(preset.resolve(&printer(&[]), &without_bed), Ok(vec![set("extruder", 210.0)]));
}

#[test]
fn cooling_down_switches_every_heater_off_and_leaves_temperature_fans() {
    let mut status = status_with_targets(&[
        ("extruder", 210.0),
        ("heater_bed", 60.0),
        ("heater_generic chamber", 40.0),
        ("temperature_fan case", 40.0),
    ]);
    status.heaters[3].cools_only = true;

    let commands = Command::CoolDown.resolve(&printer(&[]), &status);

    assert_eq!(commands, Ok(vec![set("extruder", 0.0), set("heater_bed", 0.0), set("heater_generic chamber", 0.0)]));
}

#[test]
fn pid_tuning_names_the_heater_the_way_klipper_knows_it() {
    let tune = |heater: &str, target| script(Command::PidCalibrate { heater: heater.into(), target });
    assert_eq!(tune("extruder", 230.0), "PID_CALIBRATE HEATER=extruder TARGET=230");
    assert_eq!(tune("heater_bed", 70.0), "PID_CALIBRATE HEATER=heater_bed TARGET=70");
    assert_eq!(tune("heater_generic chamber", 45.5), "PID_CALIBRATE HEATER=chamber TARGET=45.5");
}

#[test]
fn pid_tuning_needs_a_known_heater_and_a_target_it_takes() {
    let mut status = status_with_targets(&[("extruder", 0.0), ("temperature_fan case", 0.0)]);
    status.heaters[0].max_temp = Some(300.0);
    status.heaters[1].cools_only = true;
    let tune =
        |heater: &str, target| Command::PidCalibrate { heater: heater.into(), target }.resolve(&printer(&[]), &status);

    assert_eq!(tune("extruder", 230.0), Ok(vec![Command::PidCalibrate { heater: "extruder".into(), target: 230.0 }]));
    assert_matches!(tune("extruder", 310.0), Err(CommandError::TargetOutsideRange(..)));
    assert_matches!(tune("extruder", 0.0), Err(CommandError::TargetOutsideRange(..)), "off is no target");
    assert_eq!(tune("heater_bed", 70.0), Err(CommandError::UnknownHeater("heater_bed".into())));
    assert_eq!(
        tune("temperature_fan case", 40.0),
        Err(CommandError::UnknownHeater("temperature_fan case".into())),
        "the heater manager does not know it"
    );
}

#[test]
fn save_config_and_a_mesh_change_are_refused_during_a_print() {
    // SAVE_CONFIG restarts Klipper and ends the print; another mesh would change the leveling a pause resumes with.
    assert!(Command::SaveConfig.interrupts_print());
    assert!(Command::ClearBedMesh.loses_print_position());
    assert!(Command::LoadBedMesh { profile: "default".into() }.loses_print_position());
    assert!(!Command::SaveBedMesh { profile: "default".into() }.loses_print_position());
}

#[test]
fn pid_tuning_is_refused_during_a_print() {
    let tune = Command::PidCalibrate { heater: "extruder".into(), target: 230.0 };
    assert!(tune.interrupts_print());
    assert!(!tune.moves_machine() && !tune.loses_print_position());
}

#[test]
fn a_step_starts_from_the_target_shown_now() {
    let status = status_with_targets(&[("extruder", 200.0)]);
    let step = |step| Command::StepHeater { heater: "extruder".into(), step };

    assert_eq!(step(5.0).resolve(&printer(&[]), &status), Ok(vec![set("extruder", 205.0)]));
    assert_eq!(step(-5.0).resolve(&printer(&[]), &status), Ok(vec![set("extruder", 195.0)]));
    assert!(Command::StepHeater { heater: "nozzle".into(), step: 5.0 }.resolve(&printer(&[]), &status).is_err());
}

#[test]
fn loading_prefers_happy_hare_then_the_macros() {
    let macro_named = |name: &str| Command::RunMacro { name: name.into() };
    let happy_hare = PrinterStatus {
        mmu: Some(crate::sources::happy_hare::MmuStatus {
            version: "4.1.0".into(),
            enabled: true,
            ..Default::default()
        }),
        ..PrinterStatus::default()
    };
    let with_happy_hare = |command: Command| command.resolve(&printer(&["gcode_macro LOAD_FILAMENT"]), &happy_hare);

    assert_eq!(with_happy_hare(Command::LoadFilament), Ok(vec![Command::MmuLoad]));
    assert_eq!(with_happy_hare(Command::UnloadFilament), Ok(vec![Command::MmuUnload]));
    assert_eq!(resolved(Command::LoadFilament, &["gcode_macro LOAD_FILAMENT"]), Ok(vec![macro_named("LOAD_FILAMENT")]));
    assert_eq!(
        resolved(Command::UnloadFilament, &["gcode_macro UNLOAD_FILAMENT"]),
        Ok(vec![macro_named("UNLOAD_FILAMENT")])
    );
    assert!(resolved(Command::LoadFilament, &["gcode_macro UNLOAD_FILAMENT"]).is_err());
    assert!(resolved(Command::UnloadFilament, &["extruder"]).is_err());
}

#[test]
fn a_gate_is_loaded_after_selecting_it_in_the_same_script() {
    assert_eq!(script(Command::MmuLoadGate { gate: 2 }), "MMU_SELECT GATE=2\nMMU_LOAD");
}

#[test]
fn the_filament_of_a_gate_is_set_unless_happy_hare_takes_it_from_spoolman() {
    let with_support = |spoolman_support: &str| PrinterStatus {
        mmu: Some(crate::sources::happy_hare::MmuStatus {
            spoolman: crate::sources::happy_hare::SpoolmanMode::parse(spoolman_support),
            gates: vec![crate::sources::happy_hare::MmuGate { temperature: Some(215.0), ..Default::default() }],
            ..Default::default()
        }),
        ..PrinterStatus::default()
    };
    let red = |gate| Command::SetGateFilament { gate, material: None, color: Some([255, 0, 0]) };

    assert_eq!(
        red(0).resolve(&printer(&[]), &with_support("off")),
        Ok(vec![Command::RunGcode { script: "MMU_GATE_MAP GATE=0 COLOR=ff0000 NAME= VENDOR= TEMP=215".into() }])
    );
    assert!(red(0).resolve(&printer(&[]), &with_support("pull")).is_err());
    assert!(red(1).resolve(&printer(&[]), &with_support("off")).is_err());
    assert!(red(0).resolve(&printer(&[]), &PrinterStatus::default()).is_err());
}

#[test]
fn a_new_material_takes_the_default_temperature_of_happy_hare() {
    let status = PrinterStatus {
        mmu: Some(crate::sources::happy_hare::MmuStatus {
            default_extruder_temp: 200.0,
            gates: vec![crate::sources::happy_hare::MmuGate {
                material: "ASA".into(),
                temperature: Some(255.0),
                ..Default::default()
            }],
            ..Default::default()
        }),
        ..PrinterStatus::default()
    };
    let set = |material: &str| {
        Command::SetGateFilament { gate: 0, material: Some(material.into()), color: None }
            .resolve(&printer(&[]), &status)
    };

    assert_eq!(
        set("PLA"),
        Ok(vec![Command::RunGcode { script: "MMU_GATE_MAP GATE=0 MATERIAL=PLA NAME= VENDOR= TEMP=200".into() }])
    );
    assert_eq!(
        set("asa"),
        Ok(vec![Command::RunGcode { script: "MMU_GATE_MAP GATE=0 MATERIAL=asa NAME= VENDOR= TEMP=255".into() }])
    );
    let typed = Command::SetLaneTemperature { lane: LaneId::Gate(0), temperature: 244.6 };
    assert_eq!(
        typed.resolve(&printer(&[]), &status),
        Ok(vec![Command::RunGcode { script: "MMU_GATE_MAP GATE=0 TEMP=245".into() }])
    );
    let unknown = Command::SetLaneTemperature { lane: LaneId::Gate(4), temperature: 245.0 };
    assert!(unknown.resolve(&printer(&[]), &status).is_err());
}

#[test]
fn bypass_tool_map_and_endless_spool_are_happy_hare_gcode() {
    assert_eq!(script(Command::MmuSelectBypass), "MMU_SELECT BYPASS=1");
    assert_eq!(script(Command::MmuLoadBypass), "MMU_SELECT BYPASS=1\nMMU_LOAD");
    assert_eq!(script(Command::MmuMapTool { tool: 3, gate: 1 }), "MMU_TTG_MAP TOOL=3 GATE=1");
    assert_eq!(script(Command::MmuResetToolMap), "MMU_TTG_MAP RESET=1");
    assert_eq!(script(Command::MmuEndlessSpool { enabled: true }), "MMU_ENDLESS_SPOOL ENABLE=1");
    assert_eq!(script(Command::MmuSyncFeedback { enabled: true }), "MMU_SYNC_FEEDBACK ENABLE=1");
    assert_eq!(script(Command::MmuSyncFeedback { enabled: false }), "MMU_SYNC_FEEDBACK ENABLE=0");
}

#[test]
fn an_endless_spool_group_is_sent_with_the_groups_of_all_other_gates() {
    let with_groups = |groups: &[Option<u32>]| PrinterStatus {
        mmu: Some(crate::sources::happy_hare::MmuStatus {
            gates: groups
                .iter()
                .enumerate()
                .map(|(index, group)| crate::sources::happy_hare::MmuGate {
                    index,
                    endless_spool_group: *group,
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }),
        ..PrinterStatus::default()
    };
    let move_gate = |gate| Command::SetEndlessSpoolGroup { gate, group: 0 };
    let groups = [Some(0), Some(1), Some(2)];

    assert_eq!(
        move_gate(2).resolve(&printer(&[]), &with_groups(&groups)),
        Ok(vec![Command::RunGcode { script: "MMU_ENDLESS_SPOOL GROUPS=0,1,0".into() }])
    );
    assert!(move_gate(3).resolve(&printer(&[]), &with_groups(&groups)).is_err());
    assert!(move_gate(0).resolve(&printer(&[]), &with_groups(&[None, None])).is_err());

    let mut automatic = with_groups(&groups);
    automatic.mmu.as_mut().unwrap().endless_spool_auto_groups = true;
    assert_eq!(move_gate(2).resolve(&printer(&[]), &automatic), Err(CommandError::EndlessSpoolGroupsAutomatic));
}

#[test]
fn typed_gcode_is_trimmed_and_blank_input_is_dropped() {
    let gcode = |script: &str| Command::RunGcode { script: script.into() };

    assert_eq!(resolved(gcode("  G28 \n"), &[]), Ok(vec![gcode("G28")]));
    assert_eq!(resolved(gcode("   "), &[]), Ok(Vec::new()));
}

#[test]
fn other_commands_stay_as_they_are() {
    assert_eq!(resolved(Command::PausePrint, &[]), Ok(vec![Command::PausePrint]));
}

#[test]
fn intents_are_no_calls_of_their_own() {
    assert_eq!(Command::Level.to_call(), None);
    assert_eq!(Command::CoolDown.to_call(), None);
}

#[test]
fn spool_commands_make_the_spools_be_read_again() {
    assert!(Command::MeasureSpool { spool_id: 1, weight: 1.0 }.changes_spools());
    assert!(Command::AssignGateSpool { gate: 0, spool_id: None }.changes_spools());
    assert!(Command::AssignToolSpool { tool: 0, spool_id: None }.changes_spools());
    assert!(Command::AssignLaneSpool { lane: LaneId::Gate(0), spool_id: None }.changes_spools());
    assert!(Command::RefreshLaneSpool { lane: LaneId::Gate(0) }.changes_spools());
    assert!(!Command::PausePrint.changes_spools());
}

/// Happy Hare in `mode` with gate 0 holding spool 7 and gate 1 none.
fn happy_hare_in(mode: crate::sources::happy_hare::SpoolmanMode) -> PrinterStatus {
    use crate::sources::happy_hare::{MmuGate, MmuStatus};
    PrinterStatus {
        mmu: Some(MmuStatus {
            spoolman: mode,
            gates: vec![
                MmuGate { index: 0, spool_id: Some(7), temperature: Some(215.0), ..MmuGate::default() },
                MmuGate { index: 1, temperature: Some(215.0), ..MmuGate::default() },
            ],
            ..MmuStatus::default()
        }),
        ..PrinterStatus::default()
    }
}

#[test]
fn a_gate_gets_its_spool_the_way_the_mode_of_happy_hare_takes_it() {
    use crate::sources::happy_hare::SpoolmanMode::*;
    let assign = |mode, spool_id| {
        Command::AssignLaneSpool { lane: LaneId::Gate(1), spool_id }.resolve(&printer(&[]), &happy_hare_in(mode))
    };
    let gcode = |script: &str| Ok(vec![Command::RunGcode { script: script.into() }]);

    assert_eq!(assign(Off, Some(4)), Err(CommandError::NoGateSpools));
    assert_eq!(assign(Readonly, Some(4)), gcode("MMU_GATE_MAP GATE=1 SPOOLID=4"));
    assert_eq!(assign(Push, None), gcode("MMU_GATE_MAP GATE=1 SPOOLID=-1"));
    assert_eq!(assign(Pull, Some(4)), gcode("MMU_SPOOLMAN GATE=1 SPOOLID=4"));
    assert_eq!(assign(Pull, None), gcode("MMU_SPOOLMAN GATE=1"));
}

#[test]
fn the_values_of_a_gate_are_set_by_hand_only_where_the_mode_leaves_them_to_happy_hare() {
    use crate::sources::happy_hare::SpoolmanMode::*;
    let red = |gate, mode| {
        Command::SetGateFilament { gate, material: None, color: Some([255, 0, 0]) }
            .resolve(&printer(&[]), &happy_hare_in(mode))
    };
    let warm = |gate, mode| {
        Command::SetLaneTemperature { lane: LaneId::Gate(gate), temperature: 230.0 }
            .resolve(&printer(&[]), &happy_hare_in(mode))
    };

    assert!(red(0, Off).is_ok() && warm(0, Off).is_ok());
    assert!(red(1, Push).is_ok() && warm(1, Readonly).is_ok());
    assert_eq!(red(0, Push), Err(CommandError::GateValuesFromSpoolman));
    assert_eq!(warm(0, Readonly), Err(CommandError::GateValuesFromSpoolman));
    assert_eq!(red(1, Pull), Err(CommandError::GateValuesFromSpoolman));
}

#[test]
fn the_values_of_the_spool_are_taken_again_outside_a_print() {
    use crate::sources::happy_hare::SpoolmanMode::*;
    let refresh = |gate, status: &PrinterStatus| {
        Command::RefreshLaneSpool { lane: LaneId::Gate(gate) }.resolve(&printer(&[]), status)
    };
    let all_gates = Ok(vec![Command::RunGcode { script: "MMU_SPOOLMAN REFRESH=1".into() }]);

    for mode in [Readonly, Push, Pull] {
        assert_eq!(refresh(0, &happy_hare_in(mode)), all_gates);
    }
    assert_eq!(refresh(1, &happy_hare_in(Push)), Err(CommandError::NoLaneSpool));
    assert_eq!(refresh(0, &happy_hare_in(Off)), Err(CommandError::NoGateSpools));
    let mut printing = happy_hare_in(Push);
    printing.job.state = crate::sources::klipper::PrintState::Printing;
    printing.klippy_state = crate::sources::klipper::KlippyState::Ready;
    assert_eq!(refresh(0, &printing), Err(CommandError::PrintRunning));
}

#[test]
fn an_afc_lane_takes_its_spool_again_by_its_own_id() {
    use crate::sources::afc::{AfcLane, AfcStatus};
    let lane = |name: &str, spool_id| AfcLane { name: name.into(), spool_id, ..AfcLane::default() };
    let status = PrinterStatus {
        afc: Some(AfcStatus { lanes: vec![lane("lane1", Some(9)), lane("lane2", None)], ..AfcStatus::default() }),
        ..PrinterStatus::default()
    };
    let refresh =
        |name: &str| Command::RefreshLaneSpool { lane: LaneId::Afc(name.into()) }.resolve(&printer(&[]), &status);

    assert_eq!(refresh("lane1"), Ok(vec![Command::RunGcode { script: "SET_SPOOL_ID LANE=lane1 SPOOL_ID=9".into() }]));
    assert_eq!(refresh("lane2"), Err(CommandError::NoLaneSpool));
}

#[test]
fn a_spool_for_the_active_tool_macro_is_also_booked_on() {
    use crate::sources::tool_macros::ToolSpool;
    let status = PrinterStatus {
        tool_spools: vec![
            ToolSpool { tool: 0, macro_name: "T0".into(), spool_id: None, active: false },
            ToolSpool { tool: 1, macro_name: "T1".into(), spool_id: None, active: true },
        ],
        ..PrinterStatus::default()
    };
    let assign = |tool| Command::AssignToolSpool { tool, spool_id: Some(4) }.resolve(&printer(&[]), &status);

    assert_eq!(
        assign(0),
        Ok(vec![Command::RunGcode { script: "SET_GCODE_VARIABLE MACRO=T0 VARIABLE=spool_id VALUE=4".into() }])
    );
    assert_eq!(
        assign(1),
        Ok(vec![
            Command::RunGcode { script: "SET_GCODE_VARIABLE MACRO=T1 VARIABLE=spool_id VALUE=4".into() },
            Command::SetActiveSpool { spool_id: Some(4) },
        ])
    );
}

#[test]
fn light_uses_white_where_there_is_one_and_toggles_the_main_light() {
    let mut sources = printer(&["neopixel sb", "neopixel chamber"]);
    sources.klipper.led_white =
        vec![("neopixel chamber".into(), WhiteChannel::All), ("neopixel sb".into(), WhiteChannel::Some)];
    let mut status = PrinterStatus {
        leds: vec![crate::sources::klipper::Led {
            object: "neopixel chamber".into(),
            label: "Chamber".into(),
            on: false,
            level: Some(0.0),
        }],
        ..PrinterStatus::default()
    };

    let toggle = || Command::ToggleLight { light: "neopixel chamber".into() };
    let on = toggle().resolve(&sources, &status).unwrap();
    assert_eq!(script(on[0].clone()), "SET_LED LED=chamber RED=0.00 GREEN=0.00 BLUE=0.00 WHITE=1.00 SYNC=0");
    status.leds[0].on = true;
    let off = toggle().resolve(&sources, &status).unwrap();
    assert_eq!(script(off[0].clone()), "SET_LED LED=chamber RED=0.00 GREEN=0.00 BLUE=0.00 WHITE=0.00 SYNC=0");
    let mixed = Command::SetLight { led: "neopixel sb".into(), level: 0.5 }.resolve(&sources, &status).unwrap();
    assert_eq!(script(mixed[0].clone()), "SET_LED LED=sb RED=0.50 GREEN=0.50 BLUE=0.50 WHITE=0.50 SYNC=0");
    let rgb = Command::SetLight { led: "neopixel status".into(), level: 0.5 }.resolve(&sources, &status).unwrap();
    assert_eq!(script(rgb[0].clone()), "SET_LED LED=status RED=0.50 GREEN=0.50 BLUE=0.50 WHITE=0.00 SYNC=0");
    assert!(toggle().resolve(&printer(&[]), &status).is_err());
}

#[test]
fn a_wled_strip_is_switched_and_dimmed_by_moonraker() {
    let mut sources = printer(&["neopixel sb"]);
    sources.wled_strips = vec!["wled chamber".into()];
    let strip = wled::WledStrip { name: "chamber".into(), on: false, brightness: None };
    let mut status = PrinterStatus { leds: vec![strip.led()], ..PrinterStatus::default() };
    let resolve = |command: Command, status: &PrinterStatus| command.resolve(&sources, status).unwrap();
    let wled = |action| vec![Command::SetWledStrip { strip: "chamber".into(), action }];
    let dim = Command::SetLight { led: "wled chamber".into(), level: 0.5 };

    let toggle = || Command::ToggleLight { light: "wled chamber".into() };
    assert_eq!(resolve(toggle(), &status), wled(StripAction::On));
    assert_eq!(resolve(dim.clone(), &status), wled(StripAction::OnAt(0.5)));
    status.leds[0].on = true;
    assert_eq!(resolve(toggle(), &status), wled(StripAction::Off));
    assert_eq!(resolve(dim, &status), wled(StripAction::Dim(0.5)));
    let call = Command::SetWledStrip { strip: "chamber".into(), action: StripAction::Off }.to_call().unwrap();
    assert_eq!(call.method, "machine.wled.post_strip");
}

#[test]
fn tuning_steps_from_the_current_value_and_resets_to_the_configuration() {
    let mut sources = printer(&[]);
    sources.apply_settings(Some(&json!({ "printer": { "max_accel": 5000.0 } })));
    let mut status = PrinterStatus::default();
    status.motion.max_accel = 3000.0;

    let step = Command::StepTuning { key: TuningKey::MaxAccel, direction: 1.0 }.resolve(&sources, &status).unwrap();
    assert_eq!(step, [Command::SetTuning { key: TuningKey::MaxAccel, value: 3500.0 }]);
    let reset = Command::ResetTuning { key: TuningKey::MaxAccel }.resolve(&sources, &status).unwrap();
    assert_eq!(script(reset[0].clone()), "SET_VELOCITY_LIMIT ACCEL=5000");
    assert!(Command::ResetTuning { key: TuningKey::SmoothTime }.resolve(&sources, &status).is_err());
    assert!(Command::StepTuning { key: TuningKey::RetractLength, direction: 1.0 }.resolve(&sources, &status).is_err());
}

#[test]
fn a_heater_target_is_never_negative() {
    assert_eq!(resolved(set("heater_bed", -5.0), &["heater_bed"]), Ok(vec![set("heater_bed", 0.0)]));
}

#[test]
fn a_tool_spool_goes_into_the_macro_under_its_reported_name_and_is_saved_where_possible() {
    let status = PrinterStatus {
        tool_spools: vec![crate::sources::tool_macros::ToolSpool {
            tool: 1,
            macro_name: "t1".into(),
            spool_id: None,
            active: false,
        }],
        ..PrinterStatus::default()
    };
    let assign = |objects: &[&str], tool| {
        Command::AssignToolSpool { tool, spool_id: Some(4) }.resolve(&printer(objects), &status)
    };

    assert_eq!(
        assign(&["gcode_macro t1"], 1),
        Ok(vec![Command::RunGcode { script: "SET_GCODE_VARIABLE MACRO=t1 VARIABLE=spool_id VALUE=4".into() }])
    );
    assert_eq!(
        assign(&["gcode_macro t1", "save_variables"], 1),
        Ok(vec![Command::RunGcode {
            script:
                "SET_GCODE_VARIABLE MACRO=t1 VARIABLE=spool_id VALUE=4\nSAVE_VARIABLE VARIABLE=t1__spool_id VALUE=4"
                    .into()
        }])
    );
    assert_eq!(assign(&[], 0), Err(CommandError::NoToolSpoolVariable(0)));
}

#[test]
fn a_tool_spool_goes_into_the_afc_lane_mapped_to_the_tool() {
    use crate::sources::afc::{AfcLane, AfcStatus};
    let lane = AfcLane { name: "lane2".into(), tools: vec![1], ..AfcLane::default() };
    let status = PrinterStatus {
        afc: Some(AfcStatus { lanes: vec![lane], ..AfcStatus::default() }),
        ..PrinterStatus::default()
    };

    let assign = |spool_id| Command::AssignToolSpool { tool: 1, spool_id }.resolve(&printer(&[]), &status);

    assert_eq!(assign(Some(4)), Ok(vec![Command::RunGcode { script: "SET_SPOOL_ID LANE=lane2 SPOOL_ID=4".into() }]));
    assert_eq!(assign(None), Ok(vec![Command::RunGcode { script: "SET_SPOOL_ID LANE=lane2".into() }]));
}

#[test]
fn a_lane_command_becomes_the_g_code_of_its_source() {
    use crate::sources::afc::{AfcLane, AfcStatus};
    use crate::sources::happy_hare::MmuStatus;
    let lane = AfcLane { name: "lane2".into(), material: "ASA".into(), ..AfcLane::default() };
    let status = PrinterStatus {
        afc: Some(AfcStatus { lanes: vec![lane], ..AfcStatus::default() }),
        mmu: Some(MmuStatus::default()),
        ..PrinterStatus::default()
    };
    let resolve = |command: Command| command.resolve(&printer(&[]), &status);
    let gcode = |script: &str| Ok(vec![Command::RunGcode { script: script.into() }]);
    let afc = || LaneId::Afc("lane2".into());

    assert_eq!(resolve(Command::LoadLane { lane: afc() }), gcode("CHANGE_TOOL LANE=lane2"));
    assert_eq!(resolve(Command::UnloadLane { lane: afc() }), gcode("TOOL_UNLOAD LANE=lane2"));
    assert_eq!(resolve(Command::EjectLane { lane: afc() }), gcode("LANE_UNLOAD LANE=lane2"));
    assert_eq!(
        resolve(Command::AssignLaneSpool { lane: afc(), spool_id: Some(4) }),
        gcode("SET_SPOOL_ID LANE=lane2 SPOOL_ID=4")
    );
    assert_eq!(
        resolve(Command::SetLaneFilament { lane: afc(), material: Some("PETG".into()), color: Some([255, 16, 0]) }),
        gcode(
            "SET_MATERIAL LANE=lane2 MATERIAL=PETG\nAFC_SET_SPOOL_TEMP LANE=lane2 EXTRUDER_TEMP=0\n\
             SET_COLOR LANE=lane2 COLOR=FF1000"
        )
    );
    assert_eq!(
        resolve(Command::SetLaneFilament { lane: afc(), material: Some("asa".into()), color: Some([255, 16, 0]) }),
        gcode("SET_COLOR LANE=lane2 COLOR=FF1000")
    );
    assert_eq!(resolve(Command::SetLaneFilament { lane: afc(), material: None, color: None }), Ok(Vec::new()));
    assert_eq!(
        resolve(Command::SetLaneTemperature { lane: afc(), temperature: 230.0 }),
        gcode("AFC_SET_SPOOL_TEMP LANE=lane2 EXTRUDER_TEMP=230")
    );
    assert_eq!(
        resolve(Command::SetLaneTemperature { lane: LaneId::Bypass, temperature: 230.0 }),
        Err(CommandError::NotForBypass)
    );
    assert_eq!(resolve(Command::LoadLane { lane: LaneId::Gate(3) }), Ok(vec![Command::MmuLoadGate { gate: 3 }]));
    assert_eq!(resolve(Command::UnloadLane { lane: LaneId::Gate(3) }), Ok(vec![Command::MmuUnload]));
    assert_eq!(resolve(Command::EjectLane { lane: LaneId::Gate(3) }), Ok(vec![Command::MmuEject { gate: Some(3) }]));
    assert_eq!(resolve(Command::LoadLane { lane: LaneId::Bypass }), Ok(vec![Command::MmuLoadBypass]));
    assert_eq!(resolve(Command::EjectLane { lane: LaneId::Bypass }), Err(CommandError::NotForBypass));
    assert_eq!(
        resolve(Command::LoadLane { lane: LaneId::Afc("lane9".into()) }),
        Err(CommandError::UnknownLane("lane9".into()))
    );
    assert!(Command::EjectLane { lane: afc() }.moves_machine());
    assert!(!Command::AssignLaneSpool { lane: afc(), spool_id: None }.moves_machine());
    assert_eq!(resolve(Command::MapToolToLane { tool: 3, lane: afc() }), gcode("SET_MAP LANE=lane2 MAP=T3"));
    assert_eq!(
        resolve(Command::MapToolToLane { tool: 3, lane: LaneId::Gate(1) }),
        Ok(vec![Command::MmuMapTool { tool: 3, gate: 1 }])
    );
    assert_eq!(resolve(Command::MapToolToLane { tool: 0, lane: LaneId::Bypass }), Err(CommandError::NotForBypass));
    assert_eq!(resolve(Command::AfcResetFailure), gcode("RESET_FAILURE"));
    assert_eq!(resolve(Command::AfcQuietMode { enabled: true }), gcode("AFC_QUIET_MODE ENABLE=1"));
    assert_eq!(resolve(Command::AfcQuietMode { enabled: false }), gcode("AFC_QUIET_MODE ENABLE=0"));
    assert_eq!(
        resolve(Command::AfcBypass { enabled: true }),
        Ok(vec![Command::SetFilamentSensor { sensor: "filament_switch_sensor virtual_bypass".into(), enabled: true }])
    );
    assert_eq!(resolve(Command::AfcResetLane { lane: "lane2".into() }), gcode("AFC_LANE_RESET LANE=lane2"));
    assert!(Command::AfcResetLane { lane: "lane2".into() }.moves_machine());
    assert!(!Command::MapToolToLane { tool: 0, lane: afc() }.moves_machine());
}

#[test]
fn the_tool_map_resets_in_the_source_in_charge() {
    use crate::sources::afc::AfcStatus;
    let afc_only = PrinterStatus { afc: Some(AfcStatus::default()), ..PrinterStatus::default() };

    let reset = Command::ResetToolMap.resolve(&printer(&[]), &afc_only);

    assert_eq!(reset, Ok(vec![Command::RunGcode { script: "AFC_RESET_MAPPING RUNOUT=no".into() }]));
    assert_eq!(Command::ResetToolMap.resolve(&printer(&[]), &PrinterStatus::default()), Err(CommandError::NoAfc));
}

/// AFC renamed the command on 2026-08-15 (CHANGELOG.md L335-336 at main dd4adc8); Klipper's command list tells which.
#[test]
fn afc_resets_its_tool_map_under_the_name_klipper_lists() {
    use crate::sources::afc::AfcStatus;
    let afc_only = PrinterStatus { afc: Some(AfcStatus::default()), ..PrinterStatus::default() };
    let reset_with_help = |help: serde_json::Value| {
        let mut sources = printer(&[]);
        sources.apply_help(&help);
        Command::ResetToolMap.resolve(&sources, &afc_only)
    };

    let current = reset_with_help(json!({ "AFC_RESET_MAPPING": "Resets all lane mapping in AFC" }));
    let older = reset_with_help(json!({ "RESET_AFC_MAPPING": "Resets all lane mapping in AFC" }));

    assert_eq!(current, Ok(vec![Command::RunGcode { script: "AFC_RESET_MAPPING RUNOUT=no".into() }]));
    assert_eq!(older, Ok(vec![Command::RunGcode { script: "RESET_AFC_MAPPING RUNOUT=no".into() }]));

    // Without the list the current AFC is assumed; a list with neither name refuses.
    let mut asked_not = printer(&[]);
    assert_eq!(
        Command::ResetToolMap.resolve(&asked_not, &afc_only),
        Ok(vec![Command::RunGcode { script: "AFC_RESET_MAPPING RUNOUT=no".into() }])
    );
    asked_not.apply_help(&json!({ "G28": "Home" }));
    assert_eq!(Command::ResetToolMap.resolve(&asked_not, &afc_only), Err(CommandError::NoAfcResetMapping));
}

fn status_with_heads(mounted: Option<&str>) -> PrinterStatus {
    use crate::sources::toolchanger::{ToolHead, ToolchangerStatus};
    let head = |name: &str, extruder: &str| ToolHead {
        name: name.into(),
        number: name.strip_prefix('T').and_then(|number| number.parse().ok()),
        extruder: Some(extruder.into()),
        fan: None,
        active: mounted == Some(name),
    };
    PrinterStatus {
        toolchanger: Some(ToolchangerStatus {
            status: "ready".into(),
            heads: vec![head("T0", "extruder"), head("T1", "extruder1")],
            ..ToolchangerStatus::default()
        }),
        ..status_with_targets(&[("extruder", 0.0), ("extruder1", 0.0), ("heater_bed", 0.0)])
    }
}

#[test]
fn a_preset_heats_the_nozzle_of_the_mounted_head() {
    let preset = Command::ApplyPreset { extruder: 210.0, bed: 60.0 };

    let commands = preset.resolve(&printer(&[]), &status_with_heads(Some("T1")));

    assert_eq!(commands, Ok(vec![set("extruder1", 210.0), set("heater_bed", 60.0)]));
}

#[test]
fn a_preset_heats_only_the_bed_while_no_head_is_mounted() {
    let preset = Command::ApplyPreset { extruder: 210.0, bed: 60.0 };

    let commands = preset.resolve(&printer(&[]), &status_with_heads(None));

    assert_eq!(commands, Ok(vec![set("heater_bed", 60.0)]));
}

#[test]
fn head_commands_become_the_plugins_g_code() {
    let script = |command: Command| match command.to_call().unwrap().params {
        Some(params) => params["script"].as_str().unwrap().to_owned(),
        None => String::new(),
    };

    assert_eq!(script(Command::PickUpHead { head: "left".into() }), "SELECT_TOOL TOOL=left");
    assert_eq!(script(Command::InitializeToolchanger { recover: true }), "INITIALIZE_TOOLCHANGER RECOVER=1");
    assert!(Command::PickUpHead { head: "two words".into() }.to_call().is_none());
    assert_eq!(script(Command::RunTool { tool: 3 }), "T3");
}

#[test]
fn drop_head_uses_the_command_of_the_changer_the_heads_come_from() {
    use crate::sources::afc::{AfcHead, AfcStatus};
    let mut sources = printer(&[]);
    sources.klipper.has_unselect_tool = true;
    sources.klipper.has_afc_unselect_tool = true;
    let afc_heads = AfcStatus {
        heads: vec![AfcHead { name: "e0".into(), extruder: "extruder".into(), mounted: true }],
        ..AfcStatus::default()
    };
    let afc_changer = PrinterStatus { afc: Some(afc_heads), ..PrinterStatus::default() };
    let gcode = |script: &str| Ok(vec![Command::RunGcode { script: script.into() }]);

    assert_eq!(Command::DropHead.resolve(&sources, &status_with_heads(Some("T0"))), gcode("UNSELECT_TOOL"));
    assert_eq!(Command::DropHead.resolve(&sources, &afc_changer), gcode("AFC_UNSELECT_TOOL"));
    assert_eq!(Command::DropHead.resolve(&printer(&[]), &afc_changer), Err(CommandError::NoDropCommand));
    assert!(Command::DropHead.moves_machine());
}

#[test]
fn the_direct_feed_of_a_head_loads_only_while_the_head_is_mounted() {
    let head = || LaneId::Head("T1".into());
    let docked = status_with_heads(Some("T0"));
    let mounted = status_with_heads(Some("T1"));
    let sources = printer(&[]);

    assert_eq!(
        Command::LoadLane { lane: head() }.resolve(&sources, &docked),
        Err(CommandError::HeadNotMounted("T1".into()))
    );
    assert_eq!(
        Command::UnloadLane { lane: head() }.resolve(&sources, &docked),
        Err(CommandError::HeadNotMounted("T1".into()))
    );
    assert_ne!(
        Command::LoadLane { lane: head() }.resolve(&sources, &mounted),
        Err(CommandError::HeadNotMounted("T1".into()))
    );
    assert_eq!(Command::EjectLane { lane: head() }.resolve(&sources, &mounted), Err(CommandError::NotForDirectFeed));
    assert_eq!(
        Command::LoadLane { lane: LaneId::Head("T9".into()) }.resolve(&sources, &mounted),
        Err(CommandError::UnknownHead("T9".into()))
    );
}

#[test]
fn the_spool_of_a_direct_feed_is_assigned_through_the_tool_of_its_head() {
    use crate::sources::tool_macros::ToolSpool;
    let mut status = status_with_heads(Some("T0"));
    status.tool_spools = vec![ToolSpool { tool: 1, macro_name: "T1".into(), spool_id: None, active: false }];
    let assign = Command::AssignLaneSpool { lane: LaneId::Head("T1".into()), spool_id: Some(4) };

    let through_lane = assign.resolve(&printer(&[]), &status);
    let through_tool = Command::AssignToolSpool { tool: 1, spool_id: Some(4) }.resolve(&printer(&[]), &status);

    assert!(through_lane.is_ok());
    assert_eq!(through_lane, through_tool);
}

/// T0 mounted with `extruder` active; T1 docked, its `extruder1` hot with a limit of 100 mm.
fn status_with_docked_head() -> PrinterStatus {
    use crate::sources::klipper::ExtruderLimits;
    let mut status = status_with_heads(Some("T0"));
    status.extruder.active = Some("extruder".into());
    let limits = ExtruderLimits { can_extrude: true, max_extrude_only_mm: Some(100.0) };
    status.extruder.extruders.insert("extruder1".into(), limits);
    status
}

fn extrude_docked(head: &str, length: f64) -> Command {
    Command::ExtrudeDockedHead { head: head.into(), length, speed: 5.0 }
}

#[test]
fn a_docked_head_extrudes_with_its_extruder_and_hands_the_toolhead_back() {
    let resolve = |command: Command| command.resolve(&printer(&[]), &status_with_docked_head());

    let retract = resolve(extrude_docked("T1", -10.0)).unwrap().into_iter().map(script).collect::<Vec<_>>();

    assert_eq!(
        retract,
        ["SAVE_GCODE_STATE NAME=sailhand_other_extruder\nACTIVATE_EXTRUDER EXTRUDER=extruder1\nM83\nG1 E-10 F300\n\
          ACTIVATE_EXTRUDER EXTRUDER=extruder\nRESTORE_GCODE_STATE NAME=sailhand_other_extruder"]
    );
    assert!(resolve(extrude_docked("T1", 100.0)).is_ok(), "Klipper's limit itself is taken");
    assert!(extrude_docked("T1", 5.0).moves_machine());
}

#[test]
fn a_docked_head_extrudes_only_what_klipper_would_take() {
    use crate::sources::afc::{AfcHead, AfcStatus};
    let sources = printer(&[]);
    let refusal = |status: &PrinterStatus, command: Command| command.resolve(&sources, status).unwrap_err();
    let docked = status_with_docked_head;
    let afc_heads = AfcStatus {
        heads: vec![
            AfcHead { name: "e0".into(), extruder: "extruder".into(), mounted: true },
            AfcHead { name: "e1".into(), extruder: "extruder1".into(), mounted: false },
        ],
        ..AfcStatus::default()
    };
    let afc_changer = PrinterStatus { afc: Some(afc_heads), ..PrinterStatus::default() };
    let with = |change: fn(&mut PrinterStatus)| {
        let mut status = docked();
        change(&mut status);
        status
    };
    let not_ready = with(|status| status.toolchanger.as_mut().unwrap().status = "changing".into());
    let no_extruder = with(|status| status.toolchanger.as_mut().unwrap().heads[1].extruder = None);
    let no_active = with(|status| status.extruder.active = None);
    let cold = with(|status| status.extruder.extruders.get_mut("extruder1").unwrap().can_extrude = false);
    let cold_and_not_ready = with(|status| {
        status.toolchanger.as_mut().unwrap().status = "error".into();
        status.extruder.extruders.clear();
    });

    assert_eq!(refusal(&afc_changer, extrude_docked("e1", 5.0)), CommandError::NoDockedExtrude);
    assert_eq!(refusal(&PrinterStatus::default(), extrude_docked("T1", 5.0)), CommandError::NoDockedExtrude);
    assert_eq!(refusal(&docked(), extrude_docked("T9", 5.0)), CommandError::UnknownHead("T9".into()));
    assert_eq!(refusal(&docked(), extrude_docked("T0", 5.0)), CommandError::HeadMounted("T0".into()));
    assert_eq!(refusal(&not_ready, extrude_docked("T0", 5.0)), CommandError::HeadMounted("T0".into()));
    assert_eq!(refusal(&not_ready, extrude_docked("T1", 5.0)), CommandError::ChangerNotReady("changing".into()));
    assert_eq!(refusal(&cold_and_not_ready, extrude_docked("T1", 5.0)), CommandError::ChangerNotReady("error".into()));
    assert_eq!(refusal(&no_extruder, extrude_docked("T1", 5.0)), CommandError::NoHeadExtruder("T1".into()));
    assert_eq!(refusal(&no_active, extrude_docked("T1", 5.0)), CommandError::NoActiveExtruder);
    assert_eq!(refusal(&cold, extrude_docked("T1", 5.0)), CommandError::ExtruderCold("extruder1".into()));
    assert_eq!(
        refusal(&docked(), extrude_docked("T1", -100.5)),
        CommandError::ExtrudeTooLong("100.5".into(), "extruder1".into(), "100".into())
    );
}

#[test]
fn the_active_extruder_is_switched_by_its_name() {
    assert_eq!(
        script(Command::ActivateExtruder { extruder: "extruder".into() }),
        "ACTIVATE_EXTRUDER EXTRUDER=extruder"
    );
    assert!(Command::ActivateExtruder { extruder: "two words".into() }.to_call().is_none());
    assert!(Command::ActivateExtruder { extruder: "extruder".into() }.moves_machine());
}

#[test]
fn an_afc_lane_loads_while_its_head_is_docked() {
    use crate::sources::afc::{AfcHead, AfcLane, AfcStatus};
    let lane = |name: &str, extruder: &str| AfcLane {
        name: name.into(),
        unit: "Tools".into(),
        extruder: extruder.into(),
        ..AfcLane::default()
    };
    let afc = AfcStatus {
        lanes: vec![lane("e0", "extruder"), lane("e1", "extruder1")],
        heads: vec![
            AfcHead { name: "e0".into(), extruder: "extruder".into(), mounted: true },
            AfcHead { name: "e1".into(), extruder: "extruder1".into(), mounted: false },
        ],
        current_load: Some("e0".into()),
        ..AfcStatus::default()
    };
    let status = PrinterStatus { afc: Some(afc), ..PrinterStatus::default() };

    let load = Command::LoadLane { lane: LaneId::Afc("e1".into()) }.resolve(&printer(&[]), &status);

    assert_eq!(load, Ok(vec![Command::RunGcode { script: "CHANGE_TOOL LANE=e1".into() }]));
}
