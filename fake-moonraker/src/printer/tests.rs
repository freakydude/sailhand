use super::*;
use crate::files::Catalog;
use crate::gcode::parse_script;
use serde_json::json;

fn run(printer: &mut Printer, script: &str) -> Result<(), CommandError> {
    parse_script(script)?.into_iter().try_for_each(|command| printer.apply(command))
}

fn printer() -> Printer {
    Printer::new(1.0)
}

#[test]
fn extruder_heats_up_to_target_and_stops() {
    let mut printer = printer();
    run(&mut printer, "M104 S60").unwrap();

    printer.advance(Duration::from_secs(5));
    assert_eq!(printer.status()["extruder"]["temperature"], 39.0);

    printer.advance(Duration::from_secs(60));
    assert_eq!(printer.status()["extruder"]["temperature"], 60.0);
}

#[test]
fn cools_down_to_ambient_temperature() {
    let mut printer = printer();
    run(&mut printer, "M140 S40").unwrap();
    printer.advance(Duration::from_secs(60));
    run(&mut printer, "M140 S0").unwrap();

    printer.advance(Duration::from_secs(3600));

    assert_eq!(printer.status()["heater_bed"]["temperature"], 24.0);
}

#[test]
fn rejects_temperature_above_limit() {
    let error = run(&mut printer(), "M104 S350").unwrap_err();

    assert_eq!(error.message(), "Requested temperature (350.0) out of range (10.0:300.0)");
}

#[test]
fn idle_timeout_goes_from_busy_to_ready_to_idle_and_switches_off() {
    let mut printer = printer();
    assert_eq!(printer.status()["idle_timeout"]["state"], "Ready");

    run(&mut printer, "M104 S200\nG28").unwrap();
    assert_eq!(printer.status()["idle_timeout"]["state"], "Printing");

    printer.advance(Duration::from_secs(10));
    assert_eq!(printer.status()["idle_timeout"]["state"], "Ready");

    printer.advance(Duration::from_secs(600));
    let status = printer.status();
    assert_eq!(status["idle_timeout"]["state"], "Idle");
    assert_eq!(status["extruder"]["target"], 0.0);
    assert_eq!(status["toolhead"]["homed_axes"], "");
}

#[test]
fn moving_requires_homing() {
    let error = run(&mut printer(), "G90\nG0 X10").unwrap_err();

    assert_eq!(error.message(), "Must home axis first");
}

#[test]
fn moves_after_homing_and_reports_homed_axes() {
    let mut printer = printer();

    run(&mut printer, "G28 X Y\nG90\nG0 X10 Y20").unwrap();

    let status = printer.status();
    assert_eq!(status["toolhead"]["homed_axes"], "xy");
    assert_eq!(status["toolhead"]["position"], json!([10.0, 20.0, 0.0, 0.0]));
}

#[test]
fn rejects_moves_out_of_range() {
    let mut printer = printer();
    run(&mut printer, "G28").unwrap();

    let error = run(&mut printer, "G0 X500").unwrap_err();

    assert_eq!(error.message(), "Move out of range");
}

#[test]
fn extrusion_needs_a_hot_nozzle() {
    let mut printer = printer();
    assert!(run(&mut printer, "G91\nG1 E10").is_err());

    run(&mut printer, "M104 S200").unwrap();
    printer.advance(Duration::from_secs(120));

    run(&mut printer, "G1 E10").unwrap();
    assert_eq!(printer.status()["extruder"]["can_extrude"], true);
}

#[test]
fn gcode_offset_adjusts_homing_origin() {
    let mut printer = printer();

    run(&mut printer, "SET_GCODE_OFFSET Z_ADJUST=0.05\nSET_GCODE_OFFSET Z_ADJUST=0.05").unwrap();

    assert_eq!(printer.status()["gcode_move"]["homing_origin"], json!([0.0, 0.0, 0.1, 0.0]));
}

#[test]
fn absolute_moves_add_the_gcode_offset_and_the_state_comes_back() {
    let mut printer = printer();
    run(&mut printer, "G28\nSET_GCODE_OFFSET Z=-0.5\nG91").unwrap();
    run(&mut printer, "SAVE_GCODE_STATE NAME=s\nG90\nG1 Z10\nRESTORE_GCODE_STATE NAME=s").unwrap();
    assert_eq!(printer.status()["toolhead"]["position"][2], json!(9.5));
    assert_eq!(printer.status()["gcode_move"]["gcode_position"][2], json!(10.0));
    // Restored to relative positioning: a further G1 moves by its value.
    run(&mut printer, "G1 Z1").unwrap();
    assert_eq!(printer.status()["toolhead"]["position"][2], json!(10.5));
    assert!(run(&mut printer, "RESTORE_GCODE_STATE NAME=missing").is_err());
}

#[test]
fn print_runs_to_completion_and_switches_heaters_off() {
    let mut printer = printer();
    let file = Catalog::demo().find("calibration_cube.gcode").unwrap().clone();

    printer.start_print(&file).unwrap();
    assert_eq!(printer.print_state(), PrintState::Printing);
    assert_eq!(printer.status()["extruder"]["target"], 210.0);

    printer.advance(Duration::from_secs(750));
    assert_eq!(printer.status()["display_status"]["progress"], 0.5);
    assert_eq!(printer.status()["print_stats"]["info"]["current_layer"], 51);

    printer.advance(Duration::from_secs(750));
    assert_eq!(printer.print_state(), PrintState::Complete);
    assert_eq!(printer.status()["extruder"]["target"], 0.0);
}

#[test]
fn a_planned_layer_pause_pauses_the_print_at_that_layer() {
    let mut printer = printer();
    let file = Catalog::demo().find("calibration_cube.gcode").unwrap().clone();
    printer.start_print(&file).unwrap();
    run(&mut printer, "SET_PAUSE_AT_LAYER LAYER=30").unwrap();
    assert_eq!(printer.status()["gcode_macro SET_PRINT_STATS_INFO"]["pause_at_layer"]["enable"], true);

    printer.advance(Duration::from_secs(750));

    assert_eq!(printer.print_state(), PrintState::Paused);
    assert_eq!(printer.status()["gcode_macro SET_PRINT_STATS_INFO"]["pause_at_layer"]["enable"], false);
}

#[test]
fn a_print_error_ends_the_job_with_klippers_message() {
    let mut printer = printer();
    let file = Catalog::demo().find("benchy.gcode").unwrap().clone();
    printer.start_print(&file).unwrap();

    run(&mut printer, "FAKE_PRINT_ERROR").unwrap();

    let status = printer.status();
    assert_eq!(status["print_stats"]["state"], "error");
    assert_eq!(status["print_stats"]["message"], PRINT_ERROR_MESSAGE);
    assert!(run(&mut printer, "FAKE_PRINT_ERROR").is_err());
}

#[test]
fn a_paused_print_jumps_in_the_file_with_the_head_parked() {
    let mut printer = printer();
    let file = Catalog::demo().find("benchy.gcode").unwrap().clone();
    printer.start_print(&file).unwrap();
    printer.pause_print().unwrap();
    let before = printer.status();

    run(&mut printer, "FAKE_PRINT_PROGRESS PERCENT=40").unwrap();

    let after = printer.status();
    assert_eq!(after["print_stats"]["state"], "paused");
    assert_eq!(after["display_status"]["progress"], 0.4);
    let position = |status: &serde_json::Value| status["virtual_sdcard"]["file_position"].as_u64().unwrap();
    assert!(position(&after) > position(&before));
    // Not on a line of the file any more.
    assert!(printer.nozzle.is_none());
}

#[test]
fn a_print_jumped_to_its_end_is_complete() {
    let mut printer = printer();
    assert!(run(&mut printer, "FAKE_PRINT_PROGRESS PERCENT=40").is_err());
    let file = Catalog::demo().find("benchy.gcode").unwrap().clone();
    printer.start_print(&file).unwrap();

    run(&mut printer, "FAKE_PRINT_PROGRESS PERCENT=100").unwrap();

    let status = printer.status();
    assert_eq!(status["print_stats"]["state"], "complete");
    assert_eq!(status["virtual_sdcard"]["file_position"], file.text().len());
}

#[test]
fn resetting_the_file_leaves_standby_without_a_job() {
    let file = Catalog::demo().find("benchy.gcode").unwrap().clone();
    let mut printer = printer();
    printer.start_print(&file).unwrap();
    run(&mut printer, "FAKE_PRINT_PROGRESS PERCENT=100").unwrap();

    run(&mut printer, "SDCARD_RESET_FILE").unwrap();

    let status = printer.status();
    let stats = &status["print_stats"];
    assert_eq!((&stats["state"], &stats["filename"]), (&json!("standby"), &json!("")));
    assert_eq!((&stats["total_duration"], &stats["filament_used"]), (&json!(0.0), &json!(0.0)));
    assert_eq!(stats["info"]["current_layer"], json!(null));
    assert_eq!(status["virtual_sdcard"]["file_size"], 0);
}

#[test]
fn resetting_the_file_stops_a_running_print_and_keeps_the_heaters() {
    let file = Catalog::demo().find("benchy.gcode").unwrap().clone();
    let mut printer = printer();
    printer.start_print(&file).unwrap();
    let target = printer.status()["extruder"]["target"].clone();

    run(&mut printer, "SDCARD_RESET_FILE").unwrap();

    let status = printer.status();
    assert_eq!(status["print_stats"]["state"], "standby");
    assert_eq!(status["virtual_sdcard"]["is_active"], false);
    assert_eq!(status["extruder"]["target"], target);
}

#[test]
fn paused_print_does_not_progress() {
    let mut printer = printer();
    let file = Catalog::demo().find("benchy.gcode").unwrap().clone();
    printer.start_print(&file).unwrap();

    printer.pause_print().unwrap();
    printer.advance(Duration::from_secs(600));

    let status = printer.status();
    assert_eq!(status["print_stats"]["state"], "paused");
    assert_eq!(status["print_stats"]["print_duration"], 0.0);
    assert_eq!(status["print_stats"]["total_duration"], 600.0);
}

#[test]
fn cancel_requires_an_active_print() {
    let mut printer = printer();

    assert!(printer.cancel_print().is_err());
}

#[test]
fn rejects_second_print_while_one_is_running() {
    let mut printer = printer();
    let file = Catalog::demo().find("benchy.gcode").unwrap().clone();
    printer.start_print(&file).unwrap();

    let error = printer.start_print(&file).unwrap_err();

    assert_eq!(error.message(), "Print job already in progress");
}

#[test]
fn emergency_stop_shuts_down_until_restart() {
    let mut printer = printer();
    let file = Catalog::demo().find("benchy.gcode").unwrap().clone();
    printer.start_print(&file).unwrap();

    printer.emergency_stop();

    assert_eq!(printer.status()["webhooks"]["state"], "shutdown");
    assert_eq!(printer.print_state(), PrintState::Paused);
    assert!(run(&mut printer, "G28").is_err());

    printer.restart();
    assert_eq!(printer.status()["webhooks"]["state"], "ready");
    assert!(run(&mut printer, "G28").is_ok());
}

fn names(printer: &Printer) -> Vec<String> {
    printer.object_names()
}

#[test]
fn basic_profile_has_no_optional_modules() {
    let printer = Printer::with_profile(1.0, MachineProfile::basic());

    let names = names(&printer);

    assert!(names.contains(&"extruder".to_owned()));
    assert!(!names.contains(&"quad_gantry_level".to_owned()));
    assert!(!names.iter().any(|name| name.starts_with("mmu")));
    assert!(printer.status()["configfile"]["settings"].get("quad_gantry_level").is_none());
}

#[test]
fn voron_profile_adds_z_thermal_adjust_as_a_sensor_without_object() {
    let printer = Printer::with_profile(1.0, MachineProfile::voron());
    let status = printer.status();

    let adjust = &status["z_thermal_adjust"];
    assert_eq!(adjust["enabled"], true);
    let expected = 0.000315 * (printer.extruder.reading() - 150.0);
    assert!((adjust["current_z_adjust"].as_f64().unwrap() - expected).abs() < 1e-9);
    assert!(status["heaters"]["available_sensors"].as_array().unwrap().contains(&json!("z_thermal_adjust")));
    assert!(status["configfile"]["settings"]["z_thermal_adjust"].get("temp_coeff").is_some());
    assert!(!names(&Printer::with_profile(1.0, MachineProfile::basic())).contains(&"z_thermal_adjust".to_owned()));
}

#[test]
fn voron_profile_adds_quad_gantry_level() {
    let printer = Printer::with_profile(1.0, MachineProfile::voron());

    assert!(names(&printer).contains(&"quad_gantry_level".to_owned()));
    assert_eq!(printer.status()["configfile"]["settings"]["quad_gantry_level"]["max_adjust"], 10);
}

#[test]
fn exclude_object_lists_objects_and_skips_them() {
    let mut printer = Printer::with_profile(1.0, MachineProfile::voron());
    assert!(names(&printer).contains(&"exclude_object".to_owned()));
    assert_eq!(printer.status()["exclude_object"]["objects"], json!([]), "no file has defined objects yet");
    assert_eq!(printer.status()["exclude_object"]["current_object"], Value::Null, "nothing printed in standby");
    printer.start_print(&Catalog::demo().find("benchy.gcode").unwrap().clone()).unwrap();
    assert_eq!(printer.status()["exclude_object"]["objects"].as_array().unwrap().len(), print_objects::count());

    run(&mut printer, "EXCLUDE_OBJECT NAME=benchy_1\nEXCLUDE_OBJECT NAME=BENCHY_1").unwrap();
    assert_eq!(printer.status()["exclude_object"]["excluded_objects"], json!(["BENCHY_1"]));

    run(&mut printer, "EXCLUDE_OBJECT NAME=unknown").unwrap();
    run(&mut printer, "EXCLUDE_OBJECT NAME=BENCHY_0").unwrap();
    assert_eq!(printer.status()["exclude_object"]["excluded_objects"], json!(["BENCHY_0", "BENCHY_1", "UNKNOWN"]));

    run(&mut printer, "EXCLUDE_OBJECT").unwrap();
    assert_eq!(printer.status()["exclude_object"]["excluded_objects"].as_array().unwrap().len(), 3);
}

#[test]
fn a_print_reports_the_object_being_printed() {
    let mut printer = Printer::with_profile(1.0, MachineProfile::voron());
    let file = Catalog::demo().find("benchy.gcode").unwrap().clone();
    printer.start_print(&file).unwrap();
    run(&mut printer, "EXCLUDE_OBJECT NAME=BENCHY_0").unwrap();
    let current = printer.status()["exclude_object"]["current_object"].clone();
    assert!(current.is_string() && current != "BENCHY_0", "an excluded object is not printed: {current}");
}

#[test]
fn a_file_without_object_labels_defines_no_objects() {
    let mut printer = Printer::with_profile(1.0, MachineProfile::voron());
    printer.start_print(&Catalog::demo().find("calibration_cube.gcode").unwrap().clone()).unwrap();
    assert_eq!(printer.status()["exclude_object"]["objects"], json!([]));
    assert_eq!(printer.status()["exclude_object"]["current_object"], Value::Null);
}

#[test]
fn basic_profile_has_no_exclude_object() {
    let mut printer = Printer::with_profile(1.0, MachineProfile::basic());
    assert!(!names(&printer).contains(&"exclude_object".to_owned()));
    assert!(run(&mut printer, "EXCLUDE_OBJECT NAME=BENCHY_0").is_ok());
}

#[test]
fn happy_hare_profile_registers_mmu_objects_and_config() {
    let printer = Printer::with_profile(1.0, MachineProfile::happy_hare(6));

    let status = printer.status();

    assert!(names(&printer).contains(&"mmu".to_owned()));
    assert_eq!(status["mmu"]["num_gates"], 6);
    assert_eq!(status["mmu_machine"]["num_gates"], 6);
    assert!(status["configfile"]["settings"].get("mmu_machine").is_some());
}

/// Happy Hare 4.3 during an MMU pause, at ten simulated seconds per reactor second: the heater goes off after
/// `disable_heater` (600 s), the idle timeout is `timeout_pause` (72000 s) and counts once `idle_timeout` is `Ready`.
#[test]
fn an_mmu_pause_runs_the_heater_timer_and_the_long_idle_timeout_in_reactor_time() {
    let mut printer = Printer::with_profile(10.0, MachineProfile::happy_hare(4));
    printer.start_print(&Catalog::demo().find("benchy.gcode").unwrap().clone()).unwrap();
    printer.advance(Duration::from_secs(10));
    printer.pause_print().unwrap();

    let mmu = &printer.status()["mmu"];
    assert_eq!((mmu["hotend_off_time"].clone(), mmu["idle_timeout_time"].clone()), (json!(70.0), Value::Null));
    printer.advance(Duration::from_secs(1));
    assert_eq!(printer.status()["mmu"]["idle_timeout_time"], json!(7210.0));
    assert_eq!(printer.eventtime(), 11.0);

    printer.advance(Duration::from_secs(60));
    let status = printer.status();
    assert_eq!(
        (status["mmu"]["hotend_off_time"].clone(), status["extruder"]["target"].clone()),
        (Value::Null, json!(0.0))
    );
    assert_eq!(status["idle_timeout"]["state"], "Ready", "the long timeout of the pause still runs");

    printer.resume_print().unwrap();
    let mmu = &printer.status()["mmu"];
    assert_eq!((mmu["hotend_off_time"].clone(), mmu["idle_timeout_time"].clone()), (Value::Null, Value::Null));
}

#[test]
fn raw_config_holds_the_same_sections_as_strings() {
    let status = printer().status();

    assert_eq!(status["configfile"]["settings"]["extruder"]["max_temp"], 300.0);
    assert_eq!(status["configfile"]["config"]["extruder"]["max_temp"], "300.0");
}

#[test]
fn mmu_commands_are_unknown_without_happy_hare() {
    let error = run(&mut printer(), "MMU_HOME").unwrap_err();

    assert_eq!(error.message(), "Unknown command:\"MMU_HOME\"");
}

#[test]
fn tool_change_runs_through_the_printer_with_happy_hare() {
    let mut printer = Printer::with_profile(1.0, MachineProfile::happy_hare(4));

    run(&mut printer, "MMU_HOME\nT1").unwrap();

    let status = printer.status();
    assert_eq!(status["mmu"]["tool"], 1);
    assert_eq!(status["mmu"]["filament"], "Loaded");
}

#[test]
fn restart_keeps_the_machine_profile() {
    let mut printer = Printer::with_profile(1.0, MachineProfile::happy_hare(4));
    run(&mut printer, "MMU_HOME").unwrap();

    printer.restart();

    assert_eq!(printer.status()["mmu"]["is_homed"], false);
}

fn toolchanger_printer() -> Printer {
    Printer::with_profile(1.0, MachineProfile::toolchanger())
}

#[test]
fn toolchanger_profile_lists_its_objects() {
    let names = toolchanger_printer().object_names();

    for expected in [
        "extruder",
        "extruder1",
        "extruder2",
        "toolchanger",
        "tool T0",
        "tool T1",
        "tool T2",
        "gcode_macro T0",
        "gcode_macro T1",
        "gcode_macro T2",
        "save_variables",
    ] {
        assert!(names.iter().any(|name| name == expected), "missing {expected}");
    }
    assert!(!Printer::with_profile(1.0, MachineProfile::voron()).object_names().contains(&"toolchanger".to_owned()));
}

#[test]
fn toolchanger_starts_uninitialized_with_tool_0_on_the_carriage_and_known_spools() {
    let status = toolchanger_printer().status();

    // `_handle_connect`: status `uninitialized`, no active tool; the detection still sees T0.
    assert_eq!(status["toolchanger"]["status"], "uninitialized");
    assert_eq!(status["toolchanger"]["tool"], Value::Null);
    assert_eq!(status["toolchanger"]["tool_number"], -1);
    assert_eq!(status["toolchanger"]["detected_tool"], "tool T0");
    assert_eq!(status["toolchanger"]["detected_tool_number"], 0);
    assert_eq!(status["configfile"]["settings"]["toolchanger"]["initialize_on"], "first-use");
    assert_eq!(status["configfile"]["settings"]["toolchanger"]["require_tool_present"], false);
    assert!(status["configfile"]["settings"]["toolchanger"].get("error_gcode").is_none());
    assert_eq!(status["toolchanger"]["tool_names"], json!(["tool T0", "tool T1", "tool T2"]));
    assert_eq!(status["tool T0"]["detect_state"], "mounted");
    assert_eq!(status["tool T1"]["gcode_z_offset"], 0.3);
    assert_eq!(status["toolhead"]["extruder"], "extruder");
    assert_eq!(status["gcode_macro T0"]["spool_id"], 1);
    assert_eq!(status["gcode_macro T1"]["spool_id"], 3);
    assert_eq!(status["gcode_macro T2"]["spool_id"], Value::Null);
}

#[test]
fn tool_macro_switches_the_tool_and_the_toolhead_extruder() {
    let mut printer = toolchanger_printer();

    run(&mut printer, "T1").unwrap();

    let status = printer.status();
    assert_eq!(status["toolchanger"]["tool"], "tool T1");
    assert_eq!(status["toolchanger"]["detected_tool_number"], 1);
    assert_eq!(status["tool T1"]["active"], true);
    assert_eq!(status["tool T1"]["detect_state"], "mounted");
    assert_eq!(status["tool T0"]["detect_state"], "absent");
    assert_eq!(status["toolhead"]["extruder"], "extruder1");
}

#[test]
fn select_tool_accepts_number_and_name_and_rejects_unknown_tools() {
    let mut printer = toolchanger_printer();

    run(&mut printer, "SELECT_TOOL T=2").unwrap();
    assert_eq!(printer.status()["toolchanger"]["tool_number"], 2);
    run(&mut printer, "SELECT_TOOL T=1").unwrap();
    assert_eq!(printer.status()["toolchanger"]["tool_number"], 1);

    assert_eq!(run(&mut printer, "SELECT_TOOL T=7").unwrap_err().message(), "Select tool: T7 not found");
    assert_eq!(run(&mut printer, "SELECT_TOOL TOOL=T1").unwrap_err().message(), "Unknown config object 'T1'");
    assert_eq!(
        run(&mut printer, "SELECT_TOOL").unwrap_err().message(),
        "Select tool: Either TOOL or T needs to be specified"
    );
}

#[test]
fn unselect_tool_leaves_no_tool_but_keeps_the_toolhead_extruder() {
    let mut printer = toolchanger_printer();
    run(&mut printer, "T2\nUNSELECT_TOOL").unwrap();

    let status = printer.status();
    assert_eq!(status["toolchanger"]["tool"], Value::Null);
    assert_eq!(status["toolchanger"]["tool_number"], -1);
    assert_eq!(status["tool T2"]["detect_state"], "absent");
    assert_eq!(status["toolhead"]["extruder"], "extruder2");
}

#[test]
fn m104_with_t_heats_that_extruder_whichever_is_active() {
    let mut printer = toolchanger_printer();
    run(&mut printer, "T1\nM104 T0 S190\nM104 T2 S180").unwrap();

    let status = printer.status();
    assert_eq!(status["extruder"]["target"], 190.0);
    assert_eq!(status["extruder1"]["target"], 0.0);
    assert_eq!(status["extruder2"]["target"], 180.0);
    assert!(run(&mut printer, "M104 T5 S180").is_err());
}

#[test]
fn heating_follows_the_active_extruder() {
    let mut printer = toolchanger_printer();
    run(&mut printer, "T1\nM104 S200").unwrap();
    printer.advance(Duration::from_secs(10));

    let status = printer.status();
    assert_eq!(status["extruder1"]["target"], 200.0);
    assert_eq!(status["extruder"]["target"], 0.0);
    assert!(status["extruder1"]["temperature"].as_f64().unwrap() > 30.0);

    run(&mut printer, "SET_HEATER_TEMPERATURE HEATER=extruder2 TARGET=180").unwrap();
    assert_eq!(printer.status()["extruder2"]["target"], 180.0);
}

#[test]
fn set_gcode_variable_changes_a_macro_variable() {
    let mut printer = toolchanger_printer();

    run(&mut printer, "SET_GCODE_VARIABLE MACRO=T2 VARIABLE=spool_id VALUE=5").unwrap();
    assert_eq!(printer.status()["gcode_macro T2"]["spool_id"], 5);

    run(&mut printer, "SET_GCODE_VARIABLE MACRO=T1 VARIABLE=spool_id VALUE=None").unwrap();
    assert_eq!(printer.status()["gcode_macro T1"]["spool_id"], Value::Null);
}

#[test]
fn set_gcode_variable_rejects_unknown_macros_and_variables() {
    let mut printer = toolchanger_printer();

    let macro_error = run(&mut printer, "SET_GCODE_VARIABLE MACRO=T9 VARIABLE=spool_id VALUE=5").unwrap_err();
    let variable_error = run(&mut printer, "SET_GCODE_VARIABLE MACRO=T0 VARIABLE=colour VALUE=5").unwrap_err();

    assert_eq!(macro_error.message(), "The value 'T9' is not valid for MACRO. Options: 'T0', 'T1', 'T2'");
    assert_eq!(variable_error.message(), "Unknown gcode_macro variable 'colour'");
    assert!(run(&mut printer, "SET_GCODE_VARIABLE MACRO=T0 VARIABLE=SPOOL_ID VALUE=5").is_err(), "names are exact");
    assert_eq!(
        run(&mut printer, "SAVE_VARIABLE VARIABLE=T0__spool_id VALUE=5").unwrap_err().message(),
        "VARIABLE must not contain upper case"
    );
}

#[test]
fn save_variable_shows_in_save_variables() {
    let mut printer = toolchanger_printer();

    run(&mut printer, "SAVE_VARIABLE VARIABLE=t0__spool_id VALUE=4").unwrap();

    assert_eq!(printer.status()["save_variables"]["variables"]["t0__spool_id"], 4);
}

#[test]
fn activate_extruder_sets_the_toolhead_extruder() {
    let mut printer = toolchanger_printer();

    run(&mut printer, "ACTIVATE_EXTRUDER EXTRUDER=extruder2").unwrap();

    assert_eq!(printer.status()["toolhead"]["extruder"], "extruder2");
    assert!(run(&mut printer, "ACTIVATE_EXTRUDER EXTRUDER=extruder9").is_err());
}

#[test]
fn toolchanger_heads_have_fan_generic_fans_and_no_printer_fan() {
    let status = toolchanger_printer().status();

    assert_eq!(status["tool T0"]["fan"], "T0_partfan");
    assert_eq!(status["tool T2"]["fan"], "T2_partfan");
    assert_eq!(status["fan_generic T1_partfan"], json!({ "speed": 0.0, "rpm": null }));
    assert!(status.get("fan").is_none());
    assert!(status["configfile"]["settings"].get("fan").is_none());
    assert!(status["configfile"]["settings"].get("fan_generic T0_partfan").is_some());
}

#[test]
fn m106_drives_the_fan_of_the_active_tool_and_a_tool_change_moves_the_speed() {
    let mut printer = toolchanger_printer();

    run(&mut printer, "T0").unwrap();
    run(&mut printer, "M106 S127.5").unwrap();
    assert_eq!(printer.status()["fan_generic T0_partfan"]["speed"], 0.5);

    run(&mut printer, "T1").unwrap();
    let status = printer.status();
    assert_eq!(status["fan_generic T0_partfan"]["speed"], 0.0);
    assert_eq!(status["fan_generic T1_partfan"]["speed"], 0.5);

    run(&mut printer, "M107").unwrap();
    assert_eq!(printer.status()["fan_generic T1_partfan"]["speed"], 0.0);
    run(&mut printer, "SET_FAN_SPEED FAN=T2_partfan SPEED=0.25").unwrap();
    assert_eq!(printer.status()["fan_generic T2_partfan"]["speed"], 0.25);
}

#[test]
fn m106_without_an_active_tool_waits_for_the_first_tool() {
    let mut printer = toolchanger_printer();

    run(&mut printer, "M106 S255").unwrap();
    assert_eq!(printer.status()["fan_generic T0_partfan"]["speed"], 0.0);

    run(&mut printer, "T2").unwrap();
    assert_eq!(printer.status()["fan_generic T2_partfan"]["speed"], 1.0);
}

#[test]
fn other_profiles_keep_the_printer_fan() {
    let mut printer = Printer::with_profile(1.0, MachineProfile::voron());

    run(&mut printer, "M106 S255").unwrap();

    assert_eq!(printer.status()["fan"]["speed"], 1.0);
}

#[test]
fn other_profiles_report_no_tool_changer_details() {
    let mut printer = Printer::with_profile(1.0, MachineProfile::voron());

    run(&mut printer, "SELECT_TOOL T=1").unwrap();

    let status = printer.status();
    assert!(status["toolhead"].get("extruder").is_none());
    assert!(status.get("extruder1").is_none());
    assert!(status.get("save_variables").is_none());
}

#[test]
fn toolchanger_status_follows_the_fake_state_hook() {
    let mut printer = toolchanger_printer();
    assert_eq!(printer.status()["toolchanger"]["status"], "uninitialized");

    run(&mut printer, "FAKE_TOOLCHANGER_STATE STATE=ready").unwrap();
    assert_eq!(printer.status()["toolchanger"]["status"], "ready");
    run(&mut printer, "FAKE_TOOLCHANGER_STATE STATE=error").unwrap();
    assert_eq!(printer.status()["toolchanger"]["status"], "error");
    run(&mut printer, "FAKE_TOOLCHANGER_STATE STATE=uninitialized").unwrap();
    assert_eq!(printer.status()["toolchanger"]["status"], "uninitialized");
    run(&mut printer, "FAKE_TOOLCHANGER_STATE STATE=ready").unwrap();
    assert_eq!(printer.status()["toolchanger"]["status"], "ready");
    assert!(run(&mut printer, "FAKE_TOOLCHANGER_STATE STATE=bogus").is_err());
}

#[test]
fn first_use_initializes_on_the_first_tool_selection() {
    let mut printer = toolchanger_printer();

    run(&mut printer, "T1").unwrap();

    let status = printer.status();
    assert_eq!(status["toolchanger"]["status"], "ready");
    assert_eq!(status["toolchanger"]["tool_number"], 1);
}

#[test]
fn an_error_refuses_tool_changes_with_its_reason_until_initialize_toolchanger_heals() {
    let mut printer = toolchanger_printer();
    run(&mut printer, "FAKE_TOOLCHANGER_STATE STATE=ready\nT1\nFAKE_TOOLCHANGER_STATE STATE=error").unwrap();

    let error = run(&mut printer, "T2").unwrap_err();

    assert_eq!(
        error.message(),
        "Cannot select tool, toolchanger status is error, reason: Expected tool tool T1 but active is None"
    );
    // The rejected command reset the plugin (`gcode:command_error`); the reason stays.
    assert_eq!(printer.status()["toolchanger"]["status"], "uninitialized");
    assert_eq!(printer.status()["toolchanger"]["tool_number"], -1);
    // `first-use` initialises by itself at the next selection.
    run(&mut printer, "T2").unwrap();
    assert_eq!(printer.status()["toolchanger"]["tool_number"], 2);
}

#[test]
fn any_rejected_command_resets_the_plugin() {
    let mut printer = toolchanger_printer();
    run(&mut printer, "T1").unwrap();

    assert!(run(&mut printer, "SET_HEATER_TEMPERATURE HEATER=nothing TARGET=1").is_err());

    let status = printer.status();
    assert_eq!(status["toolchanger"]["status"], "uninitialized");
    assert_eq!(status["toolchanger"]["tool_number"], -1);
    assert_eq!(status["toolchanger"]["detected_tool_number"], 1);
}

#[test]
fn a_manual_changer_refuses_tool_changes_until_it_is_initialized() {
    let mut printer = Printer::with_profile(
        1.0,
        MachineProfile { initialize_on: crate::machine::InitializeOn::Manual, ..MachineProfile::toolchanger() },
    );

    let error = run(&mut printer, "T1").unwrap_err();
    assert_eq!(error.message(), "Cannot select tool, toolchanger status is uninitialized, reason: ");
    run(&mut printer, "INITIALIZE_TOOLCHANGER").unwrap();
    assert_eq!(printer.status()["toolchanger"]["tool_number"], 0);
    run(&mut printer, "T1").unwrap();
    assert_eq!(printer.status()["toolchanger"]["tool_number"], 1);
}

#[test]
fn unselect_tool_without_an_active_tool_does_nothing() {
    let mut printer = toolchanger_printer();

    run(&mut printer, "UNSELECT_TOOL").unwrap();

    assert_eq!(printer.status()["toolchanger"]["status"], "uninitialized");
}

#[test]
fn initialize_toolchanger_makes_the_detected_tool_active() {
    let mut printer = toolchanger_printer();

    run(&mut printer, "INITIALIZE_TOOLCHANGER").unwrap();

    let status = printer.status();
    assert_eq!(status["toolchanger"]["status"], "ready");
    assert_eq!(status["toolchanger"]["tool_number"], 0);
}

#[test]
fn initialize_toolchanger_with_recover_heals_an_error() {
    let mut printer = toolchanger_printer();
    run(&mut printer, "FAKE_TOOLCHANGER_STATE STATE=error\nINITIALIZE_TOOLCHANGER RECOVER=1").unwrap();

    assert_eq!(printer.status()["toolchanger"]["status"], "ready");
}

#[test]
fn recover_without_a_tool_fails() {
    let mut printer = toolchanger_printer();
    run(&mut printer, "T1\nUNSELECT_TOOL\nFAKE_TOOLCHANGER_STATE STATE=error").unwrap();

    let error = run(&mut printer, "INITIALIZE_TOOLCHANGER RECOVER=1").unwrap_err();

    assert_eq!(error.message(), "Cannot recover, no tool");
}

#[test]
fn an_error_pauses_a_running_print_only_with_error_gcode_pause() {
    let file = Catalog::demo().find("benchy.gcode").unwrap().clone();
    for (profile, expected) in
        [(MachineProfile::toolchanger(), "printing"), (MachineProfile::toolchanger_required(), "paused")]
    {
        let mut printer = Printer::with_profile(1.0, profile);
        printer.start_print(&file).unwrap();

        run(&mut printer, "FAKE_TOOLCHANGER_STATE STATE=error").unwrap();

        assert_eq!(printer.status()["print_stats"]["state"], expected);
        assert_eq!(printer.status()["toolchanger"]["status"], "error");
    }
}

#[test]
fn require_tool_present_removes_unselect_tool() {
    let mut printer = Printer::with_profile(1.0, MachineProfile::toolchanger_required());

    let error = run(&mut printer, "UNSELECT_TOOL").unwrap_err();

    assert_eq!(error.message(), "Unknown command:\"UNSELECT_TOOL\"");
    run(&mut printer, "G28").unwrap();
    assert_eq!(printer.status()["toolchanger"]["tool_number"], 0);
    run(&mut printer, "T1").unwrap();
}

#[test]
fn initialize_on_home_waits_for_the_homing() {
    let mut printer = Printer::with_profile(1.0, MachineProfile::toolchanger_required());
    let settings = printer.status()["configfile"]["settings"]["toolchanger"].clone();
    assert_eq!(settings["initialize_on"], "home");
    assert_eq!(settings["require_tool_present"], true);
    assert_eq!(settings["error_gcode"], "PAUSE");

    let error = run(&mut printer, "T1").unwrap_err();
    assert_eq!(error.message(), "Cannot select tool, toolchanger status is uninitialized, reason: ");

    run(&mut printer, "G28").unwrap();
    assert_eq!(printer.status()["toolchanger"]["status"], "ready");
    assert_eq!(printer.status()["toolchanger"]["tool_number"], 0);
}

#[test]
fn temperature_sensors_list_their_limits_and_the_mcu_runs_warm() {
    let status = printer().status();
    let settings = &status["configfile"]["settings"];

    assert_eq!(settings["temperature_sensor mcu"]["min_temp"], -273.15);
    assert_eq!(settings["temperature_sensor mcu"]["max_temp"], 105.0);
    assert_eq!(settings["temperature_sensor raspberry_pi"]["max_temp"], 100.0);
    assert_eq!(settings["extruder"]["min_extrude_temp"], 170.0);
    assert_eq!(settings["heater_bed"]["max_temp"], 120.0);
    let mcu = status["temperature_sensor mcu"]["temperature"].as_f64().unwrap();
    assert!((84.0..86.0).contains(&mcu), "{mcu}");
}

#[test]
fn fake_overshoot_lifts_the_reading_until_the_target_changes() {
    let mut printer = printer();
    run(&mut printer, "M104 S60").unwrap();
    printer.advance(Duration::from_secs(60));

    run(&mut printer, "FAKE_OVERSHOOT HEATER=extruder DELTA=20").unwrap();
    assert_eq!(printer.status()["extruder"]["temperature"], 80.0);
    assert_eq!(printer.status()["extruder"]["target"], 60.0);
    printer.advance(Duration::from_secs(10));
    assert_eq!(printer.status()["extruder"]["temperature"], 80.0);

    run(&mut printer, "FAKE_OVERSHOOT HEATER=extruder DELTA=0").unwrap();
    assert_eq!(printer.status()["extruder"]["temperature"], 60.0);

    run(&mut printer, "FAKE_OVERSHOOT HEATER=extruder DELTA=20").unwrap();
    run(&mut printer, "M104 S70").unwrap();
    printer.advance(Duration::from_secs(60));
    assert_eq!(printer.status()["extruder"]["temperature"], 70.0);
}

#[test]
fn fake_overshoot_rejects_unknown_heaters() {
    assert!(run(&mut printer(), "FAKE_OVERSHOOT HEATER=nozzle DELTA=5").is_err());
    assert!(run(&mut printer(), "FAKE_OVERSHOOT DELTA=5").is_err());
}

#[test]
fn pid_calibrate_swings_the_target_then_switches_off_and_leaves_pending_values() {
    let mut printer = printer();
    run(&mut printer, "PID_CALIBRATE HEATER=extruder TARGET=60").unwrap();
    assert_eq!(printer.status()["extruder"]["target"], 60.0, "set at once");
    assert!(printer.pid_run_wait() > Duration::ZERO, "the answer comes when the run ends");

    let mut targets = Vec::new();
    for _ in 0..200 {
        printer.advance(Duration::from_secs(1));
        let target = printer.status()["extruder"]["target"].as_f64().unwrap();
        if targets.last() != Some(&target) {
            targets.push(target);
        }
        if printer.pid_run.is_none() {
            break;
        }
    }

    assert!(targets.contains(&57.5), "TARGET - 2.5 (pc l.89): {targets:?}");
    assert_eq!(targets.last(), Some(&0.0), "the heater is off at the end (h l.127-132)");
    let pending = &printer.configfile_json()["save_config_pending_items"]["extruder"];
    assert_eq!((pending["control"].as_str(), pending["pid_Kp"].as_str()), (Some("pid"), Some("23.104")));
    assert_eq!(printer.configfile_json()["settings"]["extruder"]["pid_kp"], 21.527, "printer.cfg is unchanged");

    run(&mut printer, "SAVE_CONFIG").unwrap();
    let settings = &printer.configfile_json()["settings"]["extruder"];
    assert_eq!(settings["pid_kp"], 23.104);
    assert_eq!(printer.configfile_json()["save_config_pending_items"], json!({}));
}

#[test]
fn pid_calibrate_needs_both_parameters_and_a_known_target_in_range() {
    assert!(run(&mut printer(), "PID_CALIBRATE HEATER=extruder").is_err());
    assert!(run(&mut printer(), "PID_CALIBRATE TARGET=200").is_err());
    assert!(run(&mut printer(), "PID_CALIBRATE HEATER=extruder TARGET=500").is_err());
    assert!(run(&mut printer(), "PID_CALIBRATE HEATER=nozzle TARGET=200").is_err());
}

#[test]
fn a_shutdown_in_a_job_ends_it_in_the_history() {
    let mut printer = Printer::with_profile(1.0, MachineProfile::voron());
    printer.start_print(&Catalog::demo().find("benchy.gcode").unwrap().clone()).unwrap();
    assert_eq!(printer.ended_job(1.0), None);

    printer.emergency_stop();

    assert_eq!(printer.ended_job(1.0).unwrap()["status"], "klippy_shutdown");
}

#[test]
fn the_display_message_is_set_and_cleared_like_klipper() {
    let mut printer = printer();
    assert!(printer.status()["display_status"]["message"].is_null());
    run(&mut printer, "M117 Hello World").unwrap();
    assert_eq!(printer.status()["display_status"]["message"], "Hello World");
    run(&mut printer, "M117").unwrap();
    assert!(printer.status()["display_status"]["message"].is_null());
    run(&mut printer, "SET_DISPLAY_TEXT MSG=\"Layer 2\"").unwrap();
    assert_eq!(printer.status()["display_status"]["message"], "Layer 2");
    run(&mut printer, "SET_DISPLAY_TEXT").unwrap();
    assert!(printer.status()["display_status"]["message"].is_null());
}

#[test]
fn the_tool_macros_of_the_toolchanger_profile_declare_active_and_set_the_active_spool() {
    let mut printer = toolchanger_printer();
    let status = printer.status();
    assert_eq!(status["gcode_macro T0"]["active"], true);
    assert_eq!(status["gcode_macro T1"]["active"], false);
    assert_eq!(status["configfile"]["settings"]["gcode_macro T0"]["variable_active"], "True");

    run(&mut printer, "T1").unwrap();
    let status = printer.status();
    assert_eq!(status["gcode_macro T0"]["active"], false);
    assert_eq!(status["gcode_macro T1"]["active"], true);
    assert_eq!(printer.take_active_spool_events(), [Some(3)]);

    // T2 has no spool: Moonraker's active spool is unset instead of staying with the old head.
    run(&mut printer, "T2").unwrap();
    assert_eq!(printer.take_active_spool_events(), [None]);
}

#[test]
fn without_the_macro_profile_or_without_spoolman_the_tool_macros_set_no_active_spool() {
    for profile in [MachineProfile::toolchanger_required(), MachineProfile::toolchanger().without_spoolman().unwrap()] {
        let mut printer = Printer::with_profile(1.0, profile);
        run(&mut printer, "G28\nT1").unwrap();

        assert!(printer.status()["gcode_macro T1"].get("active").is_none());
        assert!(printer.take_active_spool_events().is_empty());
    }
}

#[test]
fn fake_mmu_pause_pauses_and_sends_happy_hares_notice() {
    let mut printer = Printer::with_profile(1.0, MachineProfile::happy_hare(4));
    printer.start_print(&Catalog::demo().find("benchy.gcode").unwrap().clone()).unwrap();
    printer.take_console();

    run(&mut printer, "FAKE_MMU_PAUSE MSG=1 BUTTONS=1").unwrap();

    assert_eq!(printer.status()["print_stats"]["state"], "paused");
    let lines = printer.take_console();
    assert_eq!(lines.first().map(String::as_str), Some("// action:prompt_begin Happy Hare Pause Notice"));
    assert!(lines.iter().any(|line| line.ends_with("text Spare spools are in the drawer under the printer")));
    assert!(lines.iter().any(|line| line.ends_with("footer_button Purge|MMU_EJECT|secondary")));
    assert_eq!(lines.last().map(String::as_str), Some("// action:prompt_show"));
}

#[test]
fn fake_mmu_pause_needs_happy_hare() {
    let mut printer = printer();
    printer.start_print(&Catalog::demo().find("benchy.gcode").unwrap().clone()).unwrap();

    assert!(run(&mut printer, "FAKE_MMU_PAUSE").is_err());
}

#[test]
fn a_klipper_sensor_has_a_section_and_switches_off_and_on() {
    let mut printer = Printer::with_profile(1.0, MachineProfile::basic());
    let enabled = |printer: &Printer| printer.status()["filament_switch_sensor runout"]["enabled"].clone();
    let settings = &printer.status()["configfile"]["settings"];
    assert_eq!(settings["filament_switch_sensor runout"]["pause_on_runout"], true);

    assert_eq!(enabled(&printer), true);
    run(&mut printer, "SET_FILAMENT_SENSOR SENSOR=runout ENABLE=0").unwrap();
    assert_eq!(enabled(&printer), false);
    run(&mut printer, "SET_FILAMENT_SENSOR SENSOR=runout ENABLE=1").unwrap();
    assert_eq!(enabled(&printer), true);
    assert!(run(&mut printer, "SET_FILAMENT_SENSOR SENSOR=missing ENABLE=0").is_err());
}

#[test]
fn happy_hares_sensors_switch_too_and_report_none_in_the_map_of_the_selected_gate() {
    // The profile has the sensors of gate 0 only (the recorded single-lane machine).
    let mut printer = Printer::with_profile(1.0, MachineProfile::happy_hare(4));
    run(&mut printer, "MMU_HOME\nMMU_SELECT GATE=0").unwrap();
    assert!(printer.status()["configfile"]["settings"].get("filament_switch_sensor mmu_entry_0").is_none());
    assert!(!printer.status()["mmu"]["sensors"]["mmu_entry"].is_null());

    run(&mut printer, "SET_FILAMENT_SENSOR SENSOR=mmu_entry_0 ENABLE=0").unwrap();
    run(&mut printer, "SET_FILAMENT_SENSOR SENSOR=filament_compression ENABLE=0").unwrap();

    let status = printer.status();
    assert_eq!(status["filament_switch_sensor mmu_entry_0"]["enabled"], false);
    assert_eq!(status["filament_switch_sensor mmu_exit_0"]["enabled"], true);
    assert!(status["mmu"]["sensors"]["mmu_entry"].is_null());
    assert!(status["mmu"]["sensors"]["filament_compression"].is_null());
    assert!(!status["mmu"]["sensors"]["mmu_exit"].is_null());
}

#[test]
fn only_the_voron_profile_replaces_the_bed_mesh_command_by_a_macro() {
    let voron = Printer::with_profile(1.0, MachineProfile::voron());
    assert_eq!(voron.renamed_macros(), [("BED_MESH_CALIBRATE", "_BED_MESH_CALIBRATE")]);
    assert_eq!(
        voron.configfile_json()["settings"]["gcode_macro BED_MESH_CALIBRATE"]["rename_existing"],
        "_BED_MESH_CALIBRATE"
    );
    assert!(Printer::with_profile(1.0, MachineProfile::basic()).renamed_macros().is_empty());
}

fn apply_probe_offset(printer: &mut Printer, script: &str) -> String {
    run(printer, script).unwrap();
    printer.take_console().join("\n")
}

fn eddy_section(printer: &Printer, part: &str) -> Value {
    printer.configfile_json()[part]["probe_eddy_current eddy"].clone()
}

#[test]
fn z_offset_apply_probe_does_nothing_without_a_babystep() {
    for profile in [MachineProfile::basic(), MachineProfile::voron()] {
        let mut printer = Printer::with_profile(1.0, profile);

        let text = apply_probe_offset(&mut printer, "Z_OFFSET_APPLY_PROBE");

        assert_eq!(text, "Nothing to do: Z Offset is 0");
        assert_eq!(printer.configfile_json()["save_config_pending"], false);
    }
}

#[test]
fn z_offset_apply_probe_moves_the_probe_z_offset_by_the_babystep() {
    let mut printer = Printer::with_profile(1.0, MachineProfile::basic());
    run(&mut printer, "SET_GCODE_OFFSET Z_ADJUST=-0.013").unwrap();

    let text = apply_probe_offset(&mut printer, "Z_OFFSET_APPLY_PROBE");

    assert_eq!(
        text,
        "probe: z_offset: 1.013\nThe SAVE_CONFIG command will update the printer config file\nwith the above and restart the printer."
    );
    assert_eq!(printer.configfile_json()["save_config_pending_items"]["probe"]["z_offset"], "1.013");
    assert_eq!(printer.configfile_json()["settings"]["probe"]["z_offset"], 1.0);

    run(&mut printer, "SAVE_CONFIG").unwrap();

    assert_eq!(printer.configfile_json()["settings"]["probe"]["z_offset"], 1.013);
}

#[test]
fn a_z_endstop_and_the_probe_beside_it_keep_separate_heights() {
    let mut printer = Printer::with_profile(1.0, MachineProfile::bltouch());
    run(&mut printer, "G28").unwrap();
    let pending = |printer: &Printer| printer.configfile_json()["save_config_pending_items"].clone();

    run(&mut printer, "Z_ENDSTOP_CALIBRATE\nTESTZ Z=-0.2\nACCEPT").unwrap();
    assert_eq!(pending(&printer), json!({ "stepper_z": { "position_endstop": "0.200" } }));
    run(&mut printer, "PROBE_CALIBRATE\nTESTZ Z=-0.3\nACCEPT").unwrap();
    assert_eq!(pending(&printer)["stepper_z"], json!({ "position_endstop": "0.200" }));
    assert_eq!(pending(&printer)["bltouch"], json!({ "z_offset": "1.300" }));

    run(&mut printer, "SAVE_CONFIG").unwrap();
    assert_eq!(printer.configfile_json()["settings"]["stepper_z"]["position_endstop"], 0.2);
    assert_eq!(printer.configfile_json()["settings"]["bltouch"]["z_offset"], 1.3);

    run(&mut printer, "SET_GCODE_OFFSET Z_ADJUST=-0.05\nZ_OFFSET_APPLY_ENDSTOP").unwrap();
    assert_eq!(pending(&printer), json!({ "stepper_z": { "position_endstop": "0.250" } }), "the probe keeps its own");
}

#[test]
fn z_offset_apply_probe_is_allowed_during_a_print_and_unknown_without_a_probe() {
    let mut printer = Printer::with_profile(1.0, MachineProfile::basic());
    let file = Catalog::demo().find("calibration_cube.gcode").unwrap().clone();
    printer.start_print(&file).unwrap();
    run(&mut printer, "SET_GCODE_OFFSET Z_ADJUST=0.1").unwrap();

    run(&mut printer, "Z_OFFSET_APPLY_PROBE").unwrap();

    assert_eq!(printer.configfile_json()["save_config_pending_items"]["probe"]["z_offset"], "0.900");
    let no_probe = MachineProfile { probe: false, ..MachineProfile::basic() };
    assert!(run(&mut Printer::with_profile(1.0, no_probe), "Z_OFFSET_APPLY_PROBE").is_err());
}

#[test]
fn z_offset_apply_probe_shifts_the_eddy_table_by_the_babystep() {
    let mut printer = Printer::with_profile(1.0, MachineProfile::voron());
    let before = eddy_section(&printer, "settings")["calibrate"].as_str().unwrap().to_owned();
    run(&mut printer, "SET_GCODE_OFFSET Z=0.1").unwrap();

    let text = apply_probe_offset(&mut printer, "Z_OFFSET_APPLY_PROBE");

    assert_eq!(text, "The SAVE_CONFIG command will update the printer config file\nand restart the printer.");
    let pending = printer.configfile_json()["save_config_pending_items"]["probe_eddy_current eddy"].clone();
    assert!(pending.get("tap_z_offset").is_none());
    let table = pending["calibrate"].as_str().unwrap();
    assert!(table.starts_with("\n-0.050000:3300000.000,0.100000:3304200.000,"), "{table}");
    assert_eq!(table.split([',', '\n']).filter(|point| point.contains(':')).count(), 48);
    assert_ne!(table, before);

    run(&mut printer, "SAVE_CONFIG").unwrap();

    assert_eq!(eddy_section(&printer, "settings")["calibrate"], table);
    assert_eq!(eddy_section(&printer, "config")["calibrate"], table);
}

#[test]
fn z_offset_apply_probe_with_method_tap_sets_tap_z_offset_and_saving_keeps_it() {
    let mut printer = Printer::with_profile(1.0, MachineProfile::voron());
    assert_eq!(eddy_section(&printer, "settings")["tap_z_offset"], 0.0);
    assert!(eddy_section(&printer, "config").get("tap_z_offset").is_none());
    run(&mut printer, "SET_GCODE_OFFSET Z_ADJUST=0.025").unwrap();

    let text = apply_probe_offset(&mut printer, "Z_OFFSET_APPLY_PROBE METHOD=TAP");

    assert_eq!(
        text,
        "probe_eddy_current eddy: tap_z_offset: -0.025\nThe SAVE_CONFIG command will update the printer config file\nwith the above and restart the printer."
    );
    let pending = printer.configfile_json()["save_config_pending_items"]["probe_eddy_current eddy"].clone();
    assert_eq!(pending["tap_z_offset"], "-0.025");
    assert!(pending.get("calibrate").is_none());
    assert_eq!(eddy_section(&printer, "settings")["tap_z_offset"], 0.0);

    run(&mut printer, "SAVE_CONFIG").unwrap();

    assert_eq!(eddy_section(&printer, "settings")["tap_z_offset"], -0.025);
    assert_eq!(eddy_section(&printer, "config")["tap_z_offset"], "-0.025");

    // The next run starts from the saved value, as Klipper reads it from `configfile.settings`.
    run(&mut printer, "Z_OFFSET_APPLY_PROBE METHOD=tap").unwrap();
    assert_eq!(
        printer.configfile_json()["save_config_pending_items"]["probe_eddy_current eddy"]["tap_z_offset"],
        "-0.050"
    );
}

#[test]
fn eddy_tap_configures_the_tap_threshold_from_the_start() {
    let plain = Printer::with_profile(1.0, MachineProfile::voron());
    assert_eq!(eddy_section(&plain, "settings")["tap_threshold"], 0.0);
    assert!(eddy_section(&plain, "config").get("tap_threshold").is_none());

    let tap = Printer::with_profile(1.0, MachineProfile::voron().with_eddy_tap().unwrap());

    assert_eq!(eddy_section(&tap, "settings")["tap_threshold"], 0.582);
    assert_eq!(eddy_section(&tap, "config")["tap_threshold"], "0.582");
    assert!(MachineProfile::basic().with_eddy_tap().is_err());
}

#[test]
fn only_the_voron_profile_configures_axis_twist_and_exclude_object_without_listing_twist() {
    let voron = Printer::with_profile(1.0, MachineProfile::voron());
    let settings = &voron.configfile_json()["settings"];
    assert_eq!(settings["axis_twist_compensation"]["calibrate_y"], 150.0);
    assert!(settings["exclude_object"].is_object());
    // The module has no `get_status`, so `printer.objects.list` does not show it.
    assert!(!names(&voron).contains(&"axis_twist_compensation".to_owned()));
    let basic = Printer::with_profile(1.0, MachineProfile::basic());
    assert!(basic.configfile_json()["settings"].get("axis_twist_compensation").is_none());
    assert!(basic.configfile_json()["settings"].get("exclude_object").is_none());
}

#[test]
fn axis_twist_and_adaptive_mesh_work_through_g_code() {
    let mut voron = Printer::with_profile(1.0, MachineProfile::voron());
    run(&mut voron, "G28").unwrap();
    run(&mut voron, "AXIS_TWIST_COMPENSATION_CALIBRATE SAMPLE_COUNT=2").unwrap();
    for _ in 0..2 {
        run(&mut voron, "TESTZ Z=-0.1\nACCEPT").unwrap();
    }
    let console = voron.take_console().join("\n");
    assert!(console.contains("Probing point 2 of 2") && console.contains("Calibration complete"), "{console}");
    assert!(voron.configfile_json()["save_config_pending_items"]["axis_twist_compensation"].is_object());

    run(&mut voron, "SAVE_CONFIG").unwrap();
    run(&mut voron, "BED_MESH_CALIBRATE ADAPTIVE=1").unwrap();
    assert!(voron.take_console().is_empty(), "no objects defined yet");
    assert_eq!(voron.status()["bed_mesh"]["profile_name"], "default");

    let mut basic = Printer::with_profile(1.0, MachineProfile::basic());
    run(&mut basic, "G28\nBED_MESH_CALIBRATE ADAPTIVE=1").unwrap();
    assert_eq!(basic.take_console(), ["Exclude objects not enabled. Using full mesh..."]);
    assert!(run(&mut basic, "AXIS_TWIST_COMPENSATION_CALIBRATE").is_err());
}

fn voron_with(profile: MachineProfile) -> Printer {
    let mut printer = Printer::with_profile(1.0, profile);
    run(&mut printer, "G28").unwrap();
    printer
}

fn pending(printer: &Printer, section: &str) -> Value {
    printer.configfile_json()["save_config_pending_items"][section].clone()
}

fn waits(printer: &mut Printer, seconds: u64) {
    printer.advance(Duration::from_secs(seconds));
}

const DRIFT: &str = "TEMPERATURE_PROBE_CALIBRATE PROBE=eddy TARGET=";

#[test]
fn the_drift_calibration_takes_samples_and_leaves_the_polynomials_for_save_config() {
    let mut printer = voron_with(MachineProfile::voron());
    assert_eq!(printer.status()["temperature_probe eddy"]["in_calibration"], false);
    assert!(run(&mut printer, "TEMPERATURE_PROBE_NEXT").is_err(), "registered only during a calibration");

    run(&mut printer, &format!("{DRIFT}37")).unwrap();
    assert_eq!(printer.status()["temperature_probe eddy"]["in_calibration"], true);
    assert_eq!(printer.status()["manual_probe"]["is_active"], true);
    run(&mut printer, "TESTZ Z=-1.6\nACCEPT").unwrap();
    assert_eq!(
        printer.take_console(),
        ["temperature_probe eddy: collected sample 1/3 at temp 31.00C, next sample scheduled at temp 33.00C"]
    );
    assert_eq!(printer.status()["manual_probe"]["is_active"], false);

    // The coil heats and the next paper test starts by itself at the scheduled temperature.
    waits(&mut printer, 19);
    assert_eq!(printer.status()["manual_probe"]["is_active"], false);
    waits(&mut printer, 2);
    assert_eq!(printer.status()["manual_probe"]["is_active"], true);
    run(&mut printer, "ACCEPT").unwrap();
    assert!(printer.take_console()[0].contains("collected sample 2/3 at temp 33.1"));

    // `TEMPERATURE_PROBE_NEXT` takes the third sample without waiting for the temperature.
    run(&mut printer, "TEMPERATURE_PROBE_NEXT").unwrap();
    assert!(run(&mut printer, "TEMPERATURE_PROBE_COMPLETE").is_err(), "a paper test is running");
    run(&mut printer, "ACCEPT\nTEMPERATURE_PROBE_COMPLETE").unwrap();
    assert_eq!(printer.status()["temperature_probe eddy"]["in_calibration"], false);
    let console = printer.take_console().join("\n");
    assert!(console.contains("temperature_probe eddy: generated 9 2D polynomials"), "{console}");
    let options = pending(&printer, "temperature_probe eddy");
    assert_eq!(options["drift_calibration_min_temp"], "31.0");
    assert_eq!(options["drift_calibration"].as_str().unwrap().lines().count(), 10);

    run(&mut printer, "SAVE_CONFIG").unwrap();
    let settings = &printer.configfile_json()["settings"]["temperature_probe eddy"];
    assert_eq!(settings["drift_calibration_min_temp"], 31.0);
    assert_eq!(settings["max_temp"], 100.0);
}

#[test]
fn the_drift_calibration_refuses_what_klipper_refuses() {
    let mut printer = Printer::with_profile(1.0, MachineProfile::voron());
    let error = |printer: &mut Printer, script: &str| run(printer, script).unwrap_err().message().to_owned();
    assert_eq!(error(&mut printer, &format!("{DRIFT}40")), "Printer must be homed before calibration");
    run(&mut printer, "G28").unwrap();
    assert_eq!(
        error(&mut printer, &format!("{DRIFT}35")),
        "Invalid STEP and/or TARGET parameters resulted in too few expected samples: 2"
    );
    assert!(error(&mut printer, &format!("{DRIFT}30")).ends_with("TARGET must be above 31.0"));
    assert_eq!(
        error(&mut printer, "TEMPERATURE_PROBE_CALIBRATE PROBE=nope TARGET=40"),
        "The value 'nope' is not valid for PROBE. Options: 'eddy'"
    );
    run(&mut printer, "MANUAL_PROBE").unwrap();
    assert_eq!(error(&mut printer, &format!("{DRIFT}40")), "Already in a manual Z probe. Use ABORT to abort it.");
    run(&mut printer, "ABORT").unwrap();
    run(&mut printer, &format!("{DRIFT}40")).unwrap();
    run(&mut printer, "ACCEPT").unwrap();
    assert!(
        error(&mut printer, &format!("{DRIFT}40")).starts_with("Already in probe drift calibration."),
        "a calibration runs"
    );
}

#[test]
fn complete_without_three_samples_and_abort_end_the_calibration_without_results() {
    let mut printer = voron_with(MachineProfile::voron());
    run(&mut printer, &format!("{DRIFT}60")).unwrap();
    run(&mut printer, "ACCEPT\nTEMPERATURE_PROBE_COMPLETE").unwrap();
    assert_eq!(printer.take_console().last().unwrap(), "temperature_probe eddy: calibration aborted");
    assert!(pending(&printer, "temperature_probe eddy").is_null());

    run(&mut printer, &format!("{DRIFT}60")).unwrap();
    run(&mut printer, "ABORT").unwrap();
    assert_eq!(printer.status()["temperature_probe eddy"]["in_calibration"], false);
    assert_eq!(printer.status()["manual_probe"]["is_active"], false);
    run(&mut printer, &format!("{DRIFT}60")).unwrap();
    run(&mut printer, "ACCEPT\nABORT").unwrap();
    assert_eq!(printer.status()["temperature_probe eddy"]["in_calibration"], false);
    assert!(!printer.configfile_json()["save_config_pending"].as_bool().unwrap());
}

#[test]
fn the_drift_commands_show_in_gcode_help_only_during_the_calibration() {
    let mut printer = voron_with(MachineProfile::voron());
    let names =
        |printer: &Printer| -> Vec<&'static str> { printer.eddy_commands().iter().map(|(name, _)| *name).collect() };
    assert!(names(&printer).contains(&"TEMPERATURE_PROBE_CALIBRATE"));
    assert!(names(&printer).contains(&"PROBE_EDDY_CURRENT_TAP_CALIBRATE"));
    assert!(!names(&printer).contains(&"TEMPERATURE_PROBE_NEXT"));
    run(&mut printer, &format!("{DRIFT}40")).unwrap();
    assert!(names(&printer).contains(&"TEMPERATURE_PROBE_NEXT"));
    assert!(names(&printer).contains(&"TEMPERATURE_PROBE_COMPLETE"));
    let basic = Printer::with_profile(1.0, MachineProfile::basic());
    assert_eq!(names(&basic), ["SET_EXTRUDER_ROTATION_DISTANCE"]);
    let sensors = printer.status()["heaters"]["available_sensors"].clone();
    assert!(sensors.as_array().unwrap().contains(&json!("temperature_probe eddy")));
}

#[test]
fn the_z_heights_with_the_tap_method_need_no_paper_test_and_a_tap_threshold() {
    let mut printer = voron_with(MachineProfile::voron());
    let script = "PROBE_EDDY_CURRENT_CALIBRATE CHIP=eddy MANUAL_METHOD=tap";
    run(&mut printer, script).unwrap();
    assert_eq!(printer.take_console(), ["!! Tap not configured"]);
    assert!(pending(&printer, "probe_eddy_current eddy").is_null());
    let error = run(&mut printer, "PROBE_EDDY_CURRENT_CALIBRATE CHIP=eddy MANUAL_METHOD=scan").unwrap_err();
    assert_eq!(error.message(), "Not supported manual method");

    let mut tap = voron_with(MachineProfile::voron().with_eddy_tap().unwrap());
    run(&mut tap, script).unwrap();
    assert_eq!(tap.status()["manual_probe"]["is_active"], false);
    assert!(pending(&tap, "probe_eddy_current eddy")["calibrate"].as_str().unwrap().contains(':'));
    assert!(pending(&tap, "temperature_probe eddy")["calibration_temp"].as_str().unwrap().starts_with("31.000000"));
    assert!(tap.take_console()[0].starts_with("temperature_probe eddy: Z Calibration Temperature set to 31.00."));

    let mut unhomed = Printer::with_profile(1.0, MachineProfile::voron().with_eddy_tap().unwrap());
    assert_eq!(run(&mut unhomed, script).unwrap_err().message(), "Must home axis first");
}

#[test]
fn the_first_setup_sets_z_without_homing_and_shows_the_force_move_section() {
    let mut printer = Printer::with_profile(1.0, MachineProfile::voron().with_eddy_fresh().unwrap());
    assert_eq!(printer.configfile_json()["settings"]["force_move"]["enable_force_move"], true);
    assert_eq!(printer.status()["toolhead"]["homed_axes"], "");

    run(&mut printer, "G28 X Y").unwrap();
    assert_eq!(printer.status()["toolhead"]["homed_axes"], "xy");
    run(&mut printer, "SET_STEPPER_ENABLE STEPPER=stepper_z\nSET_KINEMATIC_POSITION Z=25").unwrap();
    assert_eq!(printer.status()["toolhead"]["homed_axes"], "xyz");
    assert_eq!(printer.status()["toolhead"]["position"][2], 25.0);
    run(&mut printer, "PROBE_EDDY_CURRENT_CALIBRATE CHIP=eddy").unwrap();
    run(&mut printer, "ACCEPT").unwrap();
    assert!(pending(&printer, "probe_eddy_current eddy")["calibrate"].is_string());

    run(&mut printer, "SET_KINEMATIC_POSITION X=10 Y=20 SET_HOMED=x CLEAR_HOMED=zy").unwrap();
    assert_eq!(printer.status()["toolhead"]["homed_axes"], "x");
    assert_eq!(printer.status()["toolhead"]["position"][1], 20.0);
    let error = run(&mut printer, "SET_STEPPER_ENABLE STEPPER=stepper_q").unwrap_err();
    assert!(error.message().starts_with("The value 'stepper_q' is not valid for STEPPER. Options: 'stepper_x'"));
    let error = run(&mut printer, "SET_KINEMATIC_POSITION Z=high").unwrap_err();
    assert_eq!(error.message(), "Error on 'SET_KINEMATIC_POSITION Z=high': unable to parse high");
}

#[test]
fn without_an_eddy_probe_there_is_no_force_move_and_no_set_kinematic_position() {
    let mut printer = Printer::with_profile(1.0, MachineProfile::basic());
    assert!(printer.configfile_json()["settings"].get("force_move").is_none());
    let error = run(&mut printer, "SET_KINEMATIC_POSITION Z=25").unwrap_err();
    assert_eq!(error.message(), "Unknown command:\"SET_KINEMATIC_POSITION\"");
}

#[test]
fn eddy_fresh_starts_without_a_table_and_a_drive_current() {
    let fresh = Printer::with_profile(1.0, MachineProfile::voron().with_eddy_fresh().unwrap());
    let raw = eddy_section(&fresh, "config");
    assert!(raw.get("calibrate").is_none() && raw.get("reg_drive_current").is_none());
    assert_eq!(eddy_section(&fresh, "settings")["calibrate"], Value::Null);
    let normal = Printer::with_profile(1.0, MachineProfile::voron());
    assert!(eddy_section(&normal, "config").get("calibrate").is_some());
    assert!(MachineProfile::basic().with_eddy_fresh().is_err());
}

#[test]
fn z_homes_on_the_eddy_probe_only_with_a_table_and_on_its_own_endstop_always() {
    let fresh = MachineProfile::voron().with_eddy_fresh().unwrap();
    let mut by_probe = Printer::with_profile(1.0, fresh);
    assert_eq!(run(&mut by_probe, "G28").unwrap_err().message(), "Must calibrate probe_eddy_current first");
    let mut by_endstop = Printer::with_profile(1.0, fresh.with_eddy_z_endstop().unwrap());
    run(&mut by_endstop, "G28").unwrap();
    assert_eq!(by_endstop.status()["toolhead"]["homed_axes"], "xyz");
    let stepper_z = settings_of(&by_endstop, "stepper_z");
    assert_ne!(stepper_z["endstop_pin"], "probe:z_virtual_endstop");
    assert_eq!(stepper_z["position_endstop"], 0.0);
}

fn settings_of(printer: &Printer, section: &str) -> Value {
    printer.configfile_json()["settings"][section].clone()
}

#[test]
fn rotation_distance_is_read_set_and_back_to_the_config_value_after_a_restart() {
    let mut voron = Printer::with_profile(1.0, MachineProfile::voron());
    assert_eq!(settings_of(&voron, "extruder")["rotation_distance"], 22.6789511);
    assert_eq!(settings_of(&voron, "extruder")["max_extrude_only_distance"], 150.0);
    let basic = Printer::with_profile(1.0, MachineProfile::basic());
    assert_eq!(settings_of(&basic, "extruder")["max_extrude_only_distance"], 50.0);

    run(&mut voron, "SET_EXTRUDER_ROTATION_DISTANCE EXTRUDER=extruder").unwrap();
    run(&mut voron, "SET_EXTRUDER_ROTATION_DISTANCE EXTRUDER=extruder DISTANCE=21.5").unwrap();
    run(&mut voron, "SET_EXTRUDER_ROTATION_DISTANCE EXTRUDER=extruder").unwrap();
    assert_eq!(
        voron.take_console(),
        [
            "// Extruder 'extruder' rotation distance set to 22.678951",
            "// Extruder 'extruder' rotation distance set to 21.500000",
            "// Extruder 'extruder' rotation distance set to 21.500000",
        ]
    );
    assert_eq!(settings_of(&voron, "extruder")["rotation_distance"], 22.6789511, "the config does not change");

    voron.restart();
    run(&mut voron, "SET_EXTRUDER_ROTATION_DISTANCE EXTRUDER=extruder").unwrap();
    assert_eq!(voron.take_console(), ["// Extruder 'extruder' rotation distance set to 22.678951"]);
}

#[test]
fn rotation_distance_refuses_zero_an_unknown_extruder_and_a_missing_one() {
    let mut voron = Printer::with_profile(1.0, MachineProfile::voron());
    let error = run(&mut voron, "SET_EXTRUDER_ROTATION_DISTANCE EXTRUDER=extruder DISTANCE=0").unwrap_err();
    assert_eq!(error.message(), "Rotation distance can not be zero");
    let error = run(&mut voron, "SET_EXTRUDER_ROTATION_DISTANCE EXTRUDER=extruder1").unwrap_err();
    assert_eq!(error.message(), "The value 'extruder1' is not valid for EXTRUDER. Options: 'extruder'");
    let error = run(&mut voron, "SET_EXTRUDER_ROTATION_DISTANCE").unwrap_err();
    assert_eq!(error.message(), "Error on 'SET_EXTRUDER_ROTATION_DISTANCE': missing EXTRUDER");

    let mut changer = Printer::with_profile(1.0, MachineProfile::toolchanger());
    run(&mut changer, "SET_EXTRUDER_ROTATION_DISTANCE EXTRUDER=extruder1 DISTANCE=-20").unwrap();
    assert_eq!(changer.take_console(), ["// Extruder 'extruder1' rotation distance set to -20.000000"]);
    assert_eq!(settings_of(&changer, "extruder1")["rotation_distance"], 22.6789511);
}

#[test]
fn resonance_commands_exist_only_with_the_section_and_are_not_listed_as_objects() {
    let mut voron = Printer::with_profile(1.0, MachineProfile::voron());
    assert_eq!(settings_of(&voron, "resonance_tester")["accel_chip"], "adxl345");
    assert_eq!(settings_of(&voron, "resonance_tester")["probe_points"], json!([[150.0, 150.0, 20.0]]));
    assert!(settings_of(&voron, "adxl345").is_object());
    let listed = names(&voron);
    assert!(!listed.contains(&"resonance_tester".to_owned()) && !listed.contains(&"adxl345".to_owned()));

    run(&mut voron, "ACCELEROMETER_QUERY\nMEASURE_AXES_NOISE").unwrap();
    let console = voron.take_console();
    assert!(console[0].starts_with("// accelerometer values (x, y, z): "), "{console:?}");
    assert!(console[1].starts_with("// Axes noise for xy-axis accelerometer: "), "{console:?}");
    assert_eq!(voron.take_setup_wait(), Duration::from_secs(3), "one second of the query plus two of the noise");

    let mut basic = Printer::with_profile(1.0, MachineProfile::basic());
    for command in ["SHAPER_CALIBRATE", "ACCELEROMETER_QUERY", "MEASURE_AXES_NOISE"] {
        let error = run(&mut basic, command).unwrap_err();
        assert_eq!(error.message(), format!("Unknown command:\"{command}\""));
    }
}

#[test]
fn shaper_calibrate_needs_homed_axes_and_leaves_the_input_shaper_pending() {
    let mut voron = Printer::with_profile(10.0, MachineProfile::voron());
    let error = run(&mut voron, "SHAPER_CALIBRATE").unwrap_err();
    assert!(error.message().starts_with("Must home axis first: 150.000 150.000 20.000 ["), "{}", error.message());
    assert!(voron.take_console().is_empty() && voron.take_setup_wait().is_zero());

    run(&mut voron, "G28\nSHAPER_CALIBRATE AXIS=X").unwrap();
    let console = voron.take_console();
    assert!(console.contains(&"// Recommended shaper_type_x = mzv, shaper_freq_x = 53.8 Hz".to_owned()));
    assert!(voron.take_setup_wait() > Duration::ZERO);
    let pending = &voron.configfile_json()["save_config_pending_items"]["input_shaper"];
    assert_eq!(pending["shaper_type_x"], "mzv");
    assert_eq!(pending["shaper_freq_x"], "53.8");
    assert!(pending.get("shaper_type_y").is_none());
    let position = &voron.status()["toolhead"]["position"];
    assert_eq!(
        (position[0].clone(), position[1].clone(), position[2].clone()),
        (json!(150.0), json!(150.0), json!(20.0))
    );

    run(&mut voron, "SHAPER_CALIBRATE").unwrap();
    assert_eq!(voron.configfile_json()["save_config_pending_items"]["input_shaper"]["shaper_freq_y"], "46.2");
    run(&mut voron, "SAVE_CONFIG").unwrap();
    assert!(voron.configfile_json()["save_config_pending_items"].get("input_shaper").is_none());
}

#[test]
fn the_hardware_checks_answer_like_klipper() {
    let mut voron = Printer::with_profile(1.0, MachineProfile::voron());
    assert_eq!(voron.status()["query_endstops"]["last_query"], json!({}));
    run(&mut voron, "QUERY_ENDSTOPS").unwrap();
    assert_eq!(voron.take_console(), ["stepper_x:open stepper_y:open stepper_z:open"], "no `// ` for a raw answer");
    assert_eq!(voron.status()["query_endstops"]["last_query"]["stepper_x"], 0);
    assert!(names(&voron).contains(&"query_endstops".to_owned()));

    run(&mut voron, "STEPPER_BUZZ STEPPER=stepper_z1").unwrap();
    assert!(voron.take_console().is_empty(), "a buzz answers nothing");
    assert_eq!(voron.take_setup_wait(), Duration::from_secs(10));
    let error = run(&mut voron, "STEPPER_BUZZ STEPPER=stepper_q").unwrap_err();
    assert!(error.message().starts_with("The value 'stepper_q' is not valid for STEPPER. Options: 'stepper_x'"));

    // An Eddy probe has no endstop to query; PROBE_ACCURACY needs Z homed after its header.
    assert_eq!(run(&mut voron, "QUERY_PROBE").unwrap_err().message(), "Probe does not support QUERY_PROBE");
    let error = run(&mut voron, "PROBE_ACCURACY SAMPLES=5").unwrap_err();
    assert_eq!(error.message(), "Must home before probe");
    assert!(voron.take_console()[0].starts_with("// PROBE_ACCURACY at X:0.000 Y:0.000 Z:0.000 (samples=5 "));
    run(&mut voron, "G28\nPROBE_ACCURACY").unwrap();
    let console = voron.take_console();
    assert!(console[1].starts_with("// probe: at ") && console.len() == 12, "{console:?}");
    assert!(console[11].starts_with("// probe accuracy results: maximum "));
    run(&mut voron, "PROBE").unwrap();
    assert!(voron.take_console()[1].starts_with("// Result: at "));
    assert_eq!(
        run(&mut voron, "PROBE_ACCURACY SAMPLES=0").unwrap_err().message(),
        "Error on 'PROBE_ACCURACY SAMPLES=0': SAMPLES must have minimum of 1"
    );

    let mut basic = Printer::with_profile(1.0, MachineProfile::basic());
    run(&mut basic, "QUERY_PROBE").unwrap();
    assert_eq!(basic.take_console(), ["// probe: open"]);
    assert_eq!(basic.status()["probe"]["last_query"], json!(false));
    assert_eq!(basic.status()["probe"]["last_probe_position"], json!([0.0, 0.0, 0.0, 0.0]));
    let no_probe = MachineProfile { probe: false, ..MachineProfile::basic() };
    let error = run(&mut Printer::with_profile(1.0, no_probe), "PROBE_ACCURACY").unwrap_err();
    assert_eq!(error.message(), "Unknown command:\"PROBE_ACCURACY\"");
}

#[test]
fn get_position_answers_in_klippers_seven_lines() {
    let mut basic = Printer::with_profile(1.0, MachineProfile::bltouch());
    run(&mut basic, "G28\nG1 X100 Y50 Z10\nSET_GCODE_OFFSET Z=0.2").unwrap();
    basic.take_console();
    run(&mut basic, "GET_POSITION").unwrap();
    let lines: Vec<String> = basic.take_console().join("").lines().map(str::to_owned).collect();
    assert_eq!(lines.len(), 7);
    assert!(lines[0].starts_with("// mcu: stepper_x:") && lines[1].starts_with("// stepper: stepper_x:"));
    assert_eq!(lines[2], "// kinematic: X:100.000000 Y:50.000000 Z:10.000000");
    assert_eq!(lines[3], "// toolhead: X:100.000000 Y:50.000000 Z:10.000000 E:0.000000");
    assert_eq!(lines[5], "// gcode base: X:0.000000 Y:0.000000 Z:0.200000 E:0.000000");
    assert_eq!(lines[6], "// gcode homing: X:0.000000 Y:0.000000 Z:0.200000");
    // CoreXY moves the motors with x + y and x - y; the bed slinger with x and y.
    assert!(lines[1].starts_with("// stepper: stepper_x:100.000000 stepper_y:50.000000"));
    let mut voron = Printer::with_profile(1.0, MachineProfile::voron());
    run(&mut voron, "G28\nG1 X100 Y50\nGET_POSITION").unwrap();
    assert!(voron.take_console().join("").contains("stepper: stepper_x:150.000000 stepper_y:50.000000"));
}

#[test]
fn the_bltouch_profile_has_its_sections_commands_and_no_mesh() {
    let mut printer = Printer::with_profile(1.0, MachineProfile::bltouch());
    let settings = |printer: &Printer, section: &str| settings_of(printer, section);
    assert_eq!(settings(&printer, "printer")["kinematics"], "cartesian");
    assert!(settings(&printer, "bltouch").is_object() && settings(&printer, "probe").is_null());
    assert_eq!(settings(&printer, "stepper_z")["position_endstop"], 0.0);
    assert!(settings(&printer, "bed_tilt")["points"].is_array() && settings(&printer, "bed_mesh").is_null());
    assert!(settings(&printer, "tmc2209 stepper_z").is_object());
    assert!(!names(&printer).contains(&"bed_tilt".to_owned()) && !names(&printer).contains(&"bed_mesh".to_owned()));
    assert_eq!(printer.status()["probe"]["name"], "bltouch");

    run(&mut printer, "BLTOUCH_DEBUG COMMAND=pin_down\nBLTOUCH_DEBUG\nQUERY_PROBE").unwrap();
    let console = printer.take_console();
    assert_eq!(console[0], "// Sending BLTOUCH_DEBUG COMMAND=pin_down");
    assert!(console[1].starts_with("// BLTouch commands: output_mode_store, pin_down"));
    assert_eq!(console[2], "// probe: open");
    let voron = &mut Printer::with_profile(1.0, MachineProfile::voron());
    assert_eq!(run(voron, "BLTOUCH_DEBUG").unwrap_err().message(), "Unknown command:\"BLTOUCH_DEBUG\"");
}

#[test]
fn bed_tilt_calibrate_needs_homing_and_leaves_the_adjustments_pending() {
    let mut printer = Printer::with_profile(1.0, MachineProfile::bltouch());
    let error = run(&mut printer, "BED_TILT_CALIBRATE").unwrap_err();
    assert!(error.message().starts_with("Must home axis first: "), "{}", error.message());
    run(&mut printer, "G28\nBED_TILT_CALIBRATE").unwrap();
    let console = printer.take_console();
    assert_eq!(console.len(), 4);
    assert!(
        console[3].starts_with("// x_adjust: 0.000250 y_adjust: -0.000120 z_adjust: 0.043100\n// The above parameters")
    );
    let pending = &printer.configfile_json()["save_config_pending_items"]["bed_tilt"];
    assert_eq!(pending["z_adjust"], "0.043100");
    assert!(printer.take_setup_wait() > Duration::ZERO);
    let mut basic = Printer::with_profile(1.0, MachineProfile::basic());
    assert_eq!(run(&mut basic, "BED_TILT_CALIBRATE").unwrap_err().message(), "Unknown command:\"BED_TILT_CALIBRATE\"");
}

#[test]
fn endstop_phase_counts_every_z_homing_and_reports_or_saves_the_best_phase() {
    let mut printer = Printer::with_profile(1.0, MachineProfile::bltouch());
    run(&mut printer, "ENDSTOP_PHASE_CALIBRATE").unwrap();
    assert_eq!(printer.take_console(), ["// No steppers found. (Be sure to home at least once.)"]);
    assert_eq!(printer.status()["endstop_phase"]["last_home"], json!({}));
    assert_eq!(
        run(&mut printer, "ENDSTOP_PHASE_CALIBRATE STEPPER=stepper_z").unwrap_err().message(),
        "Stats not available for stepper stepper_z"
    );

    run(&mut printer, "G28 X").unwrap();
    run(&mut printer, "ENDSTOP_PHASE_CALIBRATE").unwrap();
    assert!(printer.take_console().is_empty(), "only rails with a driver have statistics");
    for _ in 0..8 {
        run(&mut printer, "G28 Z").unwrap();
    }
    assert_eq!(printer.status()["endstop_phase"]["last_home"]["stepper_z"]["phases"], 64);
    run(&mut printer, "ENDSTOP_PHASE_CALIBRATE").unwrap();
    assert_eq!(printer.take_console(), ["// stepper_z: trigger_phase=21/64 (range 20 to 22)"]);
    run(&mut printer, "ENDSTOP_PHASE_CALIBRATE STEPPER=stepper_z").unwrap();
    let pending = &printer.configfile_json()["save_config_pending_items"]["endstop_phase stepper_z"];
    assert_eq!(pending["trigger_phase"], "21/64");
    run(&mut printer, "SAVE_CONFIG").unwrap();
    assert!(!printer.configfile_json()["save_config_pending"].as_bool().unwrap());
    let mut voron = Printer::with_profile(1.0, MachineProfile::voron());
    assert!(run(&mut voron, "ENDSTOP_PHASE_CALIBRATE").is_err());
    assert!(voron.status().get("endstop_phase").is_none());
}

#[test]
fn the_load_cell_profile_probes_with_the_cell_and_answers_its_commands() {
    let mut printer = Printer::with_profile(1.0, MachineProfile::load_cell());
    assert_eq!(settings_of(&printer, "load_cell_probe")["counts_per_gram"], 1408.25);
    assert!(settings_of(&printer, "probe_eddy_current eddy").is_null());
    let probe = printer.status()["probe"].clone();
    assert_eq!(
        (probe["name"].clone(), probe["is_calibrated"].clone(), probe["force_g"].clone()),
        (json!("load_cell_probe"), json!(true), json!(0.0))
    );
    assert_eq!(probe["sample_rate"], 80.0);
    assert!(probe["is_last_tap_valid"] == json!(false));

    run(&mut printer, "LOAD_CELL_READ\nLOAD_CELL_TARE LOAD_CELL=load_cell_probe\nLOAD_CELL_DIAGNOSTIC").unwrap();
    let console = printer.take_console();
    assert_eq!(console[0], "// 0.0g (0.26%)");
    assert_eq!(console[1], "// Load cell tare value: 0.26% (21700)");
    assert_eq!(console[2], "// Collecting load cell data for 10 seconds...");
    assert_eq!(printer.take_setup_wait(), Duration::from_secs(12));
    assert_eq!(
        run(&mut printer, "LOAD_CELL_READ LOAD_CELL=other").unwrap_err().message(),
        "The value 'other' is not valid for LOAD_CELL. Options: 'load_cell_probe'"
    );

    assert_eq!(run(&mut printer, "QUERY_PROBE").unwrap_err().message(), "Probe does not support QUERY_PROBE");
    run(&mut printer, "LOAD_CELL_TEST_TAP TAPS=2").unwrap();
    let console = printer.take_console();
    assert_eq!(
        console,
        ["// Tap the load cell 2 times:", "// Tap Detected!", "// Tap Detected!", "// Test complete, 2 taps detected"]
    );
    assert_eq!(run(&mut printer, "PROBE").unwrap_err().message(), "Must home before probe");
    run(&mut printer, "G28\nPROBE").unwrap();
    assert!(printer.take_console()[1].starts_with("// Result: at "));
    let mut voron = Printer::with_profile(1.0, MachineProfile::voron());
    assert_eq!(run(&mut voron, "LOAD_CELL_READ").unwrap_err().message(), "Unknown command:\"LOAD_CELL_READ\"");
}

#[test]
fn the_load_cell_tool_registers_its_commands_only_while_it_runs() {
    let mut printer = Printer::with_profile(1.0, MachineProfile::load_cell().with_load_cell_fresh().unwrap());
    assert_eq!(printer.status()["probe"]["is_calibrated"], false);
    assert!(printer.status()["probe"].get("force_g").is_none());
    run(&mut printer, "LOAD_CELL_READ").unwrap();
    assert_eq!(printer.take_console(), ["// ---.-g (0.26%)"]);
    let helps = |printer: &Printer| printer.eddy_commands().into_iter().map(|(name, _)| name).collect::<Vec<_>>();
    assert!(helps(&printer).contains(&"LOAD_CELL_TEST_TAP") && !helps(&printer).contains(&"CALIBRATE"));
    for command in ["TARE", "CALIBRATE GRAMS=500", "ACCEPT"] {
        assert!(run(&mut printer, command).is_err(), "{command} is unknown outside the tool");
    }

    run(&mut printer, "LOAD_CELL_CALIBRATE").unwrap();
    assert!(printer.take_console()[0].starts_with("// Starting load cell calibration.\n// 1.) Remove all load"));
    assert!(["TARE", "CALIBRATE", "ACCEPT", "ABORT"].iter().all(|name| helps(&printer).contains(name)));
    assert_eq!(
        run(&mut printer, "LOAD_CELL_CALIBRATE").unwrap_err().message(),
        "Already Calibrating a Load Cell. Use ABORT to quit."
    );
    run(&mut printer, "TARE\nCALIBRATE GRAMS=500").unwrap();
    let console = printer.take_console();
    assert!(console[0].starts_with("// Load cell tare value: 0.26% (21700)"), "{console:?}");
    assert!(console.last().unwrap() == "// Accept calibration with the ACCEPT command.");
    run(&mut printer, "ACCEPT").unwrap();
    assert!(printer.take_console()[0].contains("counts_per_gram: 1410.000000"));
    assert!(!helps(&printer).contains(&"CALIBRATE"));
    assert_eq!(printer.status()["probe"]["is_calibrated"], true);
    let pending = &printer.configfile_json()["save_config_pending_items"]["load_cell_probe"];
    assert_eq!(
        (pending["counts_per_gram"].clone(), pending["reference_tare_counts"].clone()),
        (json!("1410.00000"), json!("21700"))
    );

    run(&mut printer, "LOAD_CELL_CALIBRATE\nABORT").unwrap();
    assert_eq!(printer.take_console().last().unwrap(), "// Load cell calibration aborted");
}

#[test]
fn the_load_cell_probe_is_listed_under_its_section_and_as_the_probe() {
    let names = Printer::with_profile(1.0, MachineProfile::load_cell()).object_names();
    assert!(["load_cell_probe", "probe", "gcode"].iter().all(|name| names.iter().any(|listed| listed == name)));
}

#[test]
fn the_gcode_object_lists_the_load_cell_tool_commands_only_while_it_runs() {
    let mut printer = Printer::with_profile(1.0, MachineProfile::load_cell());
    let has = |printer: &Printer, name: &str| printer.status()["gcode"]["commands"].get(name).is_some();
    assert!(has(&printer, "LOAD_CELL_CALIBRATE") && !has(&printer, "TARE"));
    run(&mut printer, "LOAD_CELL_CALIBRATE").unwrap();
    assert!(["TARE", "CALIBRATE", "ACCEPT", "ABORT"].iter().all(|name| has(&printer, name)));
    assert_eq!(printer.status()["gcode"]["commands"]["TARE"]["help"], "Tare the load cell");
    run(&mut printer, "TARE\nCALIBRATE GRAMS=500\nACCEPT").unwrap();
    assert!(!has(&printer, "TARE"));
    run(&mut printer, "LOAD_CELL_CALIBRATE\nABORT").unwrap();
    assert!(!has(&printer, "TARE"));
    assert!(Printer::with_profile(1.0, MachineProfile::voron()).status().get("gcode").is_none());
}

#[test]
fn the_rails_have_stepper_sections_with_pins_and_endstops() {
    let pin = |printer: &Printer, section: &str, option: &str| settings_of(printer, section)[option].clone();
    let voron = Printer::with_profile(1.0, MachineProfile::voron());
    assert_eq!(pin(&voron, "stepper_x", "step_pin"), "PF0");
    assert_eq!(pin(&voron, "stepper_z3", "step_pin"), "z:PA4");
    assert_eq!(pin(&voron, "stepper_z", "endstop_pin"), "probe:z_virtual_endstop");
    assert!(settings_of(&voron, "stepper_z1").is_object());
    assert!(settings_of(&voron, "stepper_z1").get("endstop_pin").is_none());
    let load_cell = Printer::with_profile(1.0, MachineProfile::load_cell());
    assert_eq!(pin(&load_cell, "stepper_z", "endstop_pin"), "probe:z_virtual_endstop");
    let basic = Printer::with_profile(1.0, MachineProfile::basic());
    assert_eq!(pin(&basic, "stepper_z", "endstop_pin"), "!P1.27");
    assert!(basic.configfile_json()["settings"].get("stepper_z1").is_none());
    let bltouch = Printer::with_profile(1.0, MachineProfile::bltouch());
    assert_eq!(pin(&bltouch, "stepper_z", "endstop_pin"), "!P1.27");
    assert_eq!(pin(&bltouch, "stepper_z", "position_endstop"), 0.0);
    assert!(run(&mut Printer::with_profile(1.0, MachineProfile::basic()), "STEPPER_BUZZ STEPPER=stepper_z1").is_err());
}

#[test]
fn probe_leaves_the_toolhead_at_the_triggered_z() {
    let mut printer = Printer::with_profile(1.0, MachineProfile::basic());
    run(&mut printer, "G28").unwrap();
    printer.take_console();
    run(&mut printer, "PROBE").unwrap();
    let console = printer.take_console();
    assert!(console[0].starts_with("// probe: at ") && console[1].starts_with("// Result: at "), "{console:?}");
    // Contact height 0.0125 plus the probe's z_offset 1.0 (`manual_probe.py` l.18-22).
    assert_eq!(printer.status()["toolhead"]["position"][2], 1.013); // 1.0125 rounded to three places
    run(&mut printer, "GET_POSITION").unwrap();
    assert!(printer.take_console()[0].contains("toolhead: X:"), "GET_POSITION shows the probed Z");
    run(&mut printer, "PROBE_ACCURACY SAMPLES=2").unwrap();
    // The last sample's trigger Z (0.0100 + 1.0) lifted by `sample_retract_dist` 2.
    assert_eq!(printer.status()["toolhead"]["position"][2], 3.01);
}

#[test]
fn probe_status_follows_probe_and_query_probe() {
    let mut printer = Printer::with_profile(1.0, MachineProfile::basic());
    let initial = printer.status()["probe"].clone();
    assert_eq!(initial["last_probe_position"], json!([0.0, 0.0, 0.0, 0.0]));
    // A failed PROBE (Z not homed) changes nothing.
    assert_eq!(run(&mut printer, "PROBE").unwrap_err().message(), "Must home before probe");
    assert_eq!(printer.status()["probe"], initial);
    run(&mut printer, "G28\nPROBE").unwrap();
    let console = printer.take_console();
    let position = printer.status()["probe"]["last_probe_position"].clone();
    let [x, y, z, pad] = [0, 1, 2, 3].map(|index| position[index].as_f64().unwrap());
    assert_eq!(pad, 0.0);
    let text = console.iter().find(|line| line.starts_with("// Result: at ")).unwrap();
    assert_eq!(*text, format!("// Result: at {x:.3},{y:.3} estimate contact at z={z:.6}"));
    run(&mut printer, "QUERY_PROBE").unwrap();
    assert_eq!(printer.status()["probe"]["last_query"], json!(false));
}

/// A print of a demo file, advanced to `share` of its estimated time.
fn printing(name: &str, share: f64) -> Printer {
    let mut printer = printer();
    let file = Catalog::demo().find(name).unwrap().clone();
    printer.start_print(&file).unwrap();
    printer.advance(Duration::from_secs_f64(share * file.estimated_time));
    printer
}

fn number(value: &Value) -> usize {
    value.as_u64().unwrap() as usize
}

/// `X`, `Y` and `E` of a move line.
fn word(line: &str, letter: char) -> Option<f64> {
    line.strip_prefix("G1 ")?.split(' ').find_map(|word| word.strip_prefix(letter)?.parse().ok())
}

/// The line that ends at `position`: from where the moves before it left the nozzle to where it goes.
fn line_ending_at(text: &str, position: usize) -> ([f64; 2], [f64; 2]) {
    let mut lines = text[..position].lines().rev();
    let last = lines.next().unwrap();
    assert!(word(last, 'E').is_some(), "not an extruding move: {last}");
    let to = [word(last, 'X').unwrap(), word(last, 'Y').unwrap()];
    let before = lines.find(|line| word(line, 'X').is_some()).unwrap();
    ([word(before, 'X').unwrap(), word(before, 'Y').unwrap()], to)
}

#[test]
fn the_file_position_lies_in_the_layer_print_stats_names_and_grows() {
    for (name, marker) in [
        ("benchy.gcode", ";LAYER_CHANGE\n"),
        ("long_job.gcode", ";LAYER_CHANGE\n"),
        ("calibration_cube.gcode", ";LAYER:"),
    ] {
        let text = &crate::gcode_text::of(name).text;
        let mut printer = printing(name, 0.0);
        let estimated = Catalog::demo().find(name).unwrap().estimated_time;
        let mut before = 0;
        for _ in 0..97 {
            let status = printer.status();
            let position = number(&status["virtual_sdcard"]["file_position"]);
            let layer = number(&status["print_stats"]["info"]["current_layer"]);

            assert_eq!(text[..position].matches(marker).count(), layer, "{name} at {position}");
            assert!(position > before, "{name}: {position} after {before}");
            assert_eq!(status["virtual_sdcard"]["file_size"], text.len());
            before = position;
            printer.advance(Duration::from_secs_f64(estimated / 100.0));
        }
    }
}

#[test]
fn the_nozzle_is_on_the_line_being_printed() {
    let text = &crate::gcode_text::of("benchy.gcode").text;
    for share in [0.0, 0.1234, 0.5, 0.8765] {
        let status = printing("benchy.gcode", share).status();
        let position = number(&status["virtual_sdcard"]["file_position"]);
        let (from, to) = line_ending_at(text, position);
        let [x, y] = [0, 1].map(|axis| status["motion_report"]["live_position"][axis].as_f64().unwrap());

        let length = (to[0] - from[0]).hypot(to[1] - from[1]);
        let via = (x - from[0]).hypot(y - from[1]) + (to[0] - x).hypot(to[1] - y);
        assert!(via - length < 0.01, "{x} {y} is not between {from:?} and {to:?}");
    }
}

#[test]
fn a_cancelled_print_has_no_file_position() {
    let mut printer = printing("benchy.gcode", 0.5);
    assert_eq!(printer.status()["virtual_sdcard"]["is_active"], true);

    printer.cancel_print().unwrap();

    assert_eq!(
        printer.status()["virtual_sdcard"],
        json!({ "file_path": null, "progress": 0.0, "is_active": false, "file_position": 0, "file_size": 0 })
    );
}

#[test]
fn a_finished_print_stays_at_the_end_of_its_file() {
    let status = printing("benchy.gcode", 1.5).status();

    let size = crate::gcode_text::of("benchy.gcode").text.len();
    assert_eq!(status["print_stats"]["state"], "complete");
    assert_eq!(status["virtual_sdcard"]["file_path"], Value::Null);
    assert_eq!(number(&status["virtual_sdcard"]["file_position"]), size);
}

#[test]
fn a_paused_print_keeps_the_nozzle_on_its_line_until_it_is_moved() {
    let mut printer = printing("benchy.gcode", 0.5);
    let printed = printer.status()["motion_report"]["live_position"].clone();

    printer.pause_print().unwrap();
    printer.advance(Duration::from_secs(60));
    assert_eq!(printer.status()["motion_report"]["live_position"], printed);
    assert_eq!(printer.status()["virtual_sdcard"]["is_active"], false);
    run(&mut printer, "G28").unwrap();

    assert_eq!(printer.status()["motion_report"]["live_position"], json!([0.0, 0.0, 0.0, 0.0]));
}
