//! What the rotation distance helper sends: `FORCE_MOVE`, the extruder steppers of AFC's lanes, `LANE_MOVE`, the
//! encoder of Happy Hare's test move and `M400`.

use super::*;
use crate::gcode::parse_script;

fn run(printer: &mut Printer, script: &str) -> Result<(), CommandError> {
    parse_script(script)?.into_iter().try_for_each(|command| printer.apply(command))
}

fn printer(profile: MachineProfile) -> Printer {
    Printer::with_profile(1.0, profile)
}

fn refusal(printer: &mut Printer, script: &str) -> String {
    run(printer, script).unwrap_err().message().to_owned()
}

fn help(printer: &Printer, command: &str) -> Option<&'static str> {
    printer.eddy_commands().into_iter().find(|(name, _)| *name == command).map(|(_, text)| text)
}

fn seconds(seconds: u64) -> Duration {
    Duration::from_secs(seconds)
}

#[test]
fn force_move_exists_only_with_enable_force_move() {
    for profile in [MachineProfile::voron(), MachineProfile::afc()] {
        let printer = printer(profile);
        assert_eq!(printer.configfile_json()["settings"]["force_move"]["enable_force_move"], true);
        assert_eq!(help(&printer, "FORCE_MOVE"), Some("Manually move a stepper; invalidates kinematics"));
    }
    for profile in [MachineProfile::afc_toolchanger(), MachineProfile::happy_hare(4), MachineProfile::basic()] {
        let mut printer = printer(profile);
        assert!(printer.configfile_json()["settings"].get("force_move").is_none());
        assert_eq!(help(&printer, "FORCE_MOVE"), None);
        assert_eq!(help(&printer, "SET_KINEMATIC_POSITION"), None);

        run(&mut printer, "FORCE_MOVE STEPPER=extruder DISTANCE=10 VELOCITY=5").unwrap();

        assert_eq!(printer.take_console(), ["// Unknown command:\"FORCE_MOVE\""]);
        assert_eq!(printer.take_setup_wait(), seconds(0));
    }
}

#[test]
fn force_move_moves_a_cold_extruder_for_distance_over_velocity() {
    let mut printer = printer(MachineProfile::voron());

    run(&mut printer, "FORCE_MOVE STEPPER=extruder DISTANCE=450 VELOCITY=5").unwrap();
    assert_eq!(printer.take_setup_wait(), seconds(90));

    run(&mut printer, "force_move stepper=extruder distance=-10 velocity=2 accel=100").unwrap();
    assert_eq!(printer.take_setup_wait(), seconds(5));
    assert!(printer.take_console().is_empty());
}

#[test]
fn force_move_takes_a_lane_stepper_by_its_quoted_section_name() {
    let mut printer = printer(MachineProfile::afc());

    run(&mut printer, "FORCE_MOVE STEPPER=\"AFC_stepper lane1\" DISTANCE=450 VELOCITY=10").unwrap();

    assert_eq!(printer.take_setup_wait(), seconds(45));
}

#[test]
fn force_move_refuses_like_klipper() {
    let mut printer = printer(MachineProfile::voron());
    let line = "FORCE_MOVE DISTANCE=10 VELOCITY=5";
    assert_eq!(refusal(&mut printer, line), format!("Error on '{line}': missing STEPPER"));
    let error = refusal(&mut printer, "FORCE_MOVE STEPPER=lane9 DISTANCE=10 VELOCITY=5");
    assert!(error.starts_with("The value 'lane9' is not valid for STEPPER. Options: 'stepper_x'"), "{error}");
    let line = "FORCE_MOVE STEPPER=extruder VELOCITY=5";
    assert_eq!(refusal(&mut printer, line), format!("Error on '{line}': missing DISTANCE"));
    let line = "FORCE_MOVE STEPPER=extruder DISTANCE=10";
    assert_eq!(refusal(&mut printer, line), format!("Error on '{line}': missing VELOCITY"));
    let line = "FORCE_MOVE STEPPER=extruder DISTANCE=10 VELOCITY=0";
    assert_eq!(refusal(&mut printer, line), format!("Error on '{line}': VELOCITY must be above 0.0"));
    let line = "FORCE_MOVE STEPPER=extruder DISTANCE=10 VELOCITY=5 ACCEL=-1";
    assert_eq!(refusal(&mut printer, line), format!("Error on '{line}': ACCEL must have minimum of 0.0"));
    assert_eq!(printer.take_setup_wait(), seconds(0));
}

#[test]
fn the_extruder_stepper_of_an_afc_lane_has_its_own_rotation_distance() {
    let mut printer = printer(MachineProfile::afc());
    let configured = |printer: &Printer, lane: &str| {
        printer.configfile_json()["settings"][format!("afc_stepper {lane}")]["rotation_distance"].clone()
    };
    assert_eq!(configured(&printer, "lane1"), 4.65);
    assert_ne!(configured(&printer, "lane1"), configured(&printer, "lane2"));
    assert!(printer.configfile_json()["settings"]["afc_stepper lane1"]["step_pin"].is_string());

    run(&mut printer, "SET_EXTRUDER_ROTATION_DISTANCE EXTRUDER=lane1").unwrap();
    run(&mut printer, "SET_EXTRUDER_ROTATION_DISTANCE EXTRUDER=lane1 DISTANCE=4.5").unwrap();
    run(&mut printer, "SET_EXTRUDER_ROTATION_DISTANCE EXTRUDER=lane2").unwrap();

    let own = configured(&printer, "lane2").as_f64().unwrap();
    assert_eq!(
        printer.take_console(),
        [
            "// Extruder 'lane1' rotation distance set to 4.650000".to_owned(),
            "// Extruder 'lane1' rotation distance set to 4.500000".to_owned(),
            format!("// Extruder 'lane2' rotation distance set to {own:.6}"),
        ]
    );
    assert_eq!(help(&printer, "SET_EXTRUDER_ROTATION_DISTANCE"), Some("Set extruder rotation distance"));
}

#[test]
fn a_lane_without_a_stepper_is_no_extruder() {
    let mut printer = printer(MachineProfile::afc_toolchanger());

    let error = refusal(&mut printer, "SET_EXTRUDER_ROTATION_DISTANCE EXTRUDER=e0");

    assert!(error.starts_with("The value 'e0' is not valid for EXTRUDER"), "{error}");
}

#[test]
fn lane_move_takes_the_time_of_afcs_move_speeds() {
    let mut printer = printer(MachineProfile::afc());
    for (script, expected) in [
        ("LANE_MOVE LANE=lane1 DISTANCE=450", 4.5),
        ("LANE_MOVE LANE=lane1 DISTANCE=-100", 4.0),
        ("AFC_QUIET_MODE ENABLE=1\nLANE_MOVE LANE=lane1 DISTANCE=450", 9.0),
    ] {
        run(&mut printer, script).unwrap();
        let (lines, wait) = printer.take_deferred();
        assert!(lines.is_empty());
        assert_eq!(wait, Duration::from_secs_f64(expected), "{script}");
        assert!(printer.take_console().is_empty());
    }
}

#[test]
fn lane_move_refuses_distance_zero_with_an_error_line_and_ends_well() {
    let mut printer = printer(MachineProfile::afc());

    run(&mut printer, "LANE_MOVE LANE=lane1 DISTANCE=0").unwrap();
    run(&mut printer, "LANE_MOVE LANE=lane1").unwrap();

    let expected = "!! Distance to move cannot be zero";
    assert_eq!(printer.take_console(), [expected, expected]);
    assert_eq!(printer.take_deferred().1, seconds(0));
}

#[test]
fn lane_move_is_refused_while_printing_unless_forced() {
    let mut printer = printer(MachineProfile::afc());
    let file = crate::files::Catalog::demo().find("calibration_cube.gcode").unwrap().clone();
    printer.start_print(&file).unwrap();

    run(&mut printer, "LANE_MOVE LANE=lane1 DISTANCE=0").unwrap();
    assert_eq!(printer.take_console(), ["!! Cannot move lane while printer is printing"]);

    run(&mut printer, "LANE_MOVE LANE=lane1 DISTANCE=50 FORCE=1").unwrap();
    assert!(printer.take_console().is_empty());
    assert_eq!(printer.take_deferred().1, seconds(2));
}

#[test]
fn lane_move_checks_the_lane_and_the_numbers_like_klipper() {
    let mut printer = printer(MachineProfile::afc());
    let line = "LANE_MOVE DISTANCE=10";
    assert_eq!(refusal(&mut printer, line), format!("Error on '{line}': missing LANE"));
    let error = refusal(&mut printer, "LANE_MOVE LANE=lane9 DISTANCE=10");
    assert!(error.starts_with("The value 'lane9' is not valid for LANE"), "{error}");
    let line = "LANE_MOVE LANE=lane1 DISTANCE=far";
    assert_eq!(refusal(&mut printer, line), format!("Error on '{line}': unable to parse far"));
    let line = "LANE_MOVE LANE=lane1 DISTANCE=10 FORCE=yes";
    assert_eq!(refusal(&mut printer, line), format!("Error on '{line}': unable to parse yes"));
}

#[test]
fn m400_waits_until_the_extrusion_is_over() {
    let mut printer = printer(MachineProfile::voron());
    run(&mut printer, "M104 S200").unwrap();
    printer.advance(seconds(3600));

    run(&mut printer, "M83\nG1 E100 F300").unwrap();
    assert_eq!(printer.take_setup_wait(), seconds(0), "G1 does not wait");

    printer.advance(seconds(5));
    run(&mut printer, "M400").unwrap();
    assert_eq!(printer.take_setup_wait(), seconds(15), "what is left of the move");

    run(&mut printer, "M400").unwrap();
    assert_eq!(printer.take_setup_wait(), seconds(0));
}

#[test]
fn m400_follows_the_feed_rate_of_the_saved_state() {
    let mut printer = printer(MachineProfile::voron());
    run(&mut printer, "M104 S200\nG1 F600").unwrap();
    printer.advance(seconds(3600));

    run(&mut printer, "SAVE_GCODE_STATE NAME=move\nM83\nG1 E-50 F300\nRESTORE_GCODE_STATE NAME=move\nG1 E50\nM400")
        .unwrap();

    // 10 s at 5 mm/s, then 5 s at the restored 10 mm/s; `G1 E50` is absolute again, from -50 to 50.
    assert_eq!(printer.take_setup_wait(), seconds(20));
}

#[test]
fn a_test_move_counts_at_the_encoder_and_takes_its_speed() {
    let mut printer = printer(MachineProfile::happy_hare_encoder(4));
    let position = |printer: &Printer| printer.status()["mmu"]["encoder"]["encoder_pos"].as_f64().unwrap();
    let before = position(&printer);

    run(&mut printer, "MMU_TEST_MOVE MOVE=450 SPEED=5 GRIP=1").unwrap();
    assert_eq!(position(&printer), round(before + 450.0, 1));
    assert_eq!(printer.take_deferred().1, seconds(90));

    // The encoder counts pulses in either direction.
    run(&mut printer, "MMU_TEST_MOVE MOVE=-10.04").unwrap();
    assert_eq!(position(&printer), round(before + 460.04, 1));
    assert_eq!(printer.take_deferred().1, seconds(2));
}
