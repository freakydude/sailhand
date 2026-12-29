//! The printer objects as Klipper reports them, one function per object group.

use super::*;

/// Of the nozzle and the filament on a line being printed, in mm/s (made up: 0.45 x 0.2 mm lines at 120 mm/s).
const PRINT_VELOCITIES: (f64, f64) = (120.0, 4.5);

impl Printer {
    pub fn object_names(&self) -> Vec<String> {
        match self.status() {
            Value::Object(objects) => objects.into_iter().map(|(name, _)| name).collect(),
            _ => Vec::new(),
        }
    }

    pub fn status(&self) -> Value {
        let mut objects = self.core_status();
        self.add_modules(&mut objects);
        self.add_sensors(&mut objects);
        self.add_toolchanger_status(&mut objects);
        self.add_afc_status(&mut objects);
        self.add_mmu_variables(&mut objects);
        if let Some(retraction) = self.retraction {
            objects.insert("firmware_retraction".to_owned(), retraction_json(retraction));
        }
        for name in MACROS {
            objects.insert(format!("gcode_macro {name}"), json!({}));
        }
        objects.insert(format!("gcode_macro {PRINT_STATS_INFO_MACRO}"), self.layer_pause.macro_status());
        for (name, _) in self.renamed_macros() {
            objects.insert(format!("gcode_macro {name}"), json!({}));
        }
        self.apply_sensor_switches(&mut objects);
        let heaters = self.heaters_json(&objects);
        objects.insert("heaters".to_owned(), heaters);
        Value::Object(objects)
    }

    /// Klipper's `heaters`: the sensors are what the temperature store keeps (Moonraker builds it from this list),
    /// heaters register as heater and sensor; TMC drivers register only as monitors (`klippy/extras/heaters.py`,
    /// `tmc.py`).
    fn heaters_json(&self, objects: &Map<String, Value>) -> Value {
        let samples = self.temperature_samples();
        let heaters: Vec<&String> =
            samples.iter().filter(|(_, sample)| sample.heater.is_some()).map(|(name, _)| name).collect();
        let mut sensors: Vec<&String> = samples.iter().map(|(name, _)| name).collect();
        let z_thermal_adjust = "z_thermal_adjust".to_owned();
        if self.profile.z_thermal_adjust {
            // The module registers its own sensor with `heaters`, which makes it an available sensor.
            sensors.push(&z_thermal_adjust);
        }
        let monitors: Vec<&String> = objects.keys().filter(|name| name.starts_with("tmc2240 ")).collect();
        json!({ "available_heaters": heaters, "available_sensors": sensors, "available_monitors": monitors })
    }

    /// The objects that a machine profile or a module adds: gantry, objects to exclude, calibration, MMU, devices.
    fn add_modules(&self, objects: &mut Map<String, Value>) {
        if self.profile.quad_gantry_level {
            objects.insert("quad_gantry_level".to_owned(), json!({ "applied": self.gantry_leveled }));
        }
        if self.profile.exclude_object {
            objects.insert("exclude_object".to_owned(), self.exclude_object_json());
        }
        if self.profile.z_thermal_adjust {
            let temperature = self.extruder.reading();
            objects.insert(
                "z_thermal_adjust".to_owned(),
                json!({
                    "enabled": true,
                    "temperature": temperature,
                    // Klipper starts both at 0 and only widens them, so the minimum stays 0 (`z_thermal_adjust.py`).
                    "measured_min_temp": 0.0,
                    "measured_max_temp": temperature,
                    // `-temp_coeff * (T - ref)` (`klippy/extras/z_thermal_adjust.py`)
                    "current_z_adjust": -Z_THERMAL_TEMP_COEFF * (temperature - Z_THERMAL_REF_TEMP),
                }),
            );
        }
        objects.extend(self.calibration.status());
        self.add_setup_status(objects);
        if let Some(mmu) = &self.mmu {
            objects.extend(mmu.status(self.print_state.as_str()));
        }
        if let Some(devices) = &self.devices {
            let inputs = DeviceInputs {
                nozzle_temperature: self.extruder.reading(),
                steppers_enabled: self.homed.iter().any(|homed| *homed),
            };
            objects.extend(devices.status(inputs));
        }
    }

    /// Temperature and filament sensors beside the heaters.
    /// Happy Hare's calibration in `save_variables`, beside what a tool changer saves there.
    fn add_mmu_variables(&self, objects: &mut Map<String, Value>) {
        let Some(mmu) = &self.mmu else { return };
        let object = objects.entry("save_variables").or_insert_with(|| json!({ "variables": {} }));
        if let Some(variables) = object.get_mut("variables").and_then(Value::as_object_mut) {
            variables.extend(mmu.saved_variables());
        }
    }

    fn add_sensors(&self, objects: &mut Map<String, Value>) {
        if let Some(chamber) = self.chamber {
            objects.insert("heater_generic chamber".to_owned(), chamber.to_json());
        }
        let host = round(self.host_temperature(), 2);
        objects.insert("temperature_sensor raspberry_pi".to_owned(), sensor_status(host, HOST_TEMPERATURE));
        objects.insert(
            "temperature_sensor mcu".to_owned(),
            sensor_status(round(self.mcu_temperature(), 2), MCU_TEMPERATURE),
        );
        // Like Klipper: the sensor type `temperature_host` adds its own object beside the section.
        objects.insert("temperature_host raspberry_pi".to_owned(), json!({ "temperature": host }));
        if let Some(mmu) = &self.mmu {
            // The profiles with units list all sensors of their units; the older ones the first few of one unit.
            let limit = if self.profile.mmu_units.is_some() { usize::MAX } else { self.profile.filament_sensors };
            for (name, detected) in mmu.filament_sensors(self.print_state.as_str()).into_iter().take(limit) {
                objects.insert(name, json!({ "enabled": true, "filament_detected": detected }));
            }
            return;
        }
        if self.profile.runout_sensor {
            objects.insert(RUNOUT_SENSOR.to_owned(), json!({ "enabled": true, "filament_detected": true }));
        }
        for (index, name) in FILAMENT_SENSORS.iter().take(self.profile.filament_sensors).enumerate() {
            objects.insert((*name).to_owned(), json!({ "enabled": true, "filament_detected": index != 1 }));
        }
    }

    /// What `SET_FILAMENT_SENSOR` did: `enabled` of the sensor object, and `None` in `mmu.sensors` for a sensor of
    /// the selected gate that Happy Hare then treats as absent (`check_sensor`).
    fn apply_sensor_switches(&self, objects: &mut Map<String, Value>) {
        for object in &self.sensors_off {
            if let Some(Value::Object(sensor)) = objects.get_mut(object) {
                sensor.insert("enabled".to_owned(), json!(false));
            }
            let reported = self.mmu.as_ref().and_then(|mmu| mmu.reported_sensor(object));
            if let (Some(key), Some(Value::Object(mmu))) = (reported, objects.get_mut("mmu"))
                && let Some(sensors) = mmu.get_mut("sensors").and_then(Value::as_object_mut)
                && let Some(state) = sensors.get_mut(key)
            {
                *state = Value::Null;
            }
        }
    }

    fn exclude_object_json(&self) -> Value {
        json!({
            "objects": print_objects::objects(self.object_definitions()),
            "excluded_objects": self.excluded_objects,
            "current_object": self.current_object(),
        })
    }

    fn core_status(&self) -> Map<String, Value> {
        let (live_velocity, live_extruder_velocity) = if self.nozzle.is_some() { PRINT_VELOCITIES } else { (0.0, 0.0) };
        let Value::Object(mut objects) = json!({
            "webhooks": { "state": self.klippy.as_str(), "state_message": self.klippy.message() },
            "idle_timeout": { "state": self.idle_state(), "printing_time": 0.0 },
            "heater_bed": self.bed.to_json(),
            "extruder": self.extruder_json(),
            "toolhead": self.toolhead_json(),
            "gcode_move": {
                "homing_origin": [0.0, 0.0, self.z_offset, 0.0],
                "gcode_position": self.gcode_position(),
                "speed": 1500.0,
                "speed_factor": self.speed_factor,
                "extrude_factor": self.extrude_factor,
            },
            "print_stats": self.print_stats_json(),
            "virtual_sdcard": self.virtual_sdcard_json(),
            "display_status": { "progress": round(self.progress(), 4), "message": self.display_message },
            "motion_report": {
                "live_position": self.live_position(),
                "live_velocity": live_velocity,
                "live_extruder_velocity": live_extruder_velocity,
                "steppers": ["stepper_x", "stepper_y", "stepper_z", "extruder"],
                "trapq": ["toolhead", "extruder"],
            },
            "configfile": self.configfile_json(),
        }) else {
            unreachable!("json! object literal");
        };
        // With fans on the heads the plugin refuses `[fan]` (`toolchanger.py` Z.800-801).
        if self.has_printer_fan() {
            objects.insert("fan".to_owned(), json!({ "speed": self.fan_speed, "rpm": null }));
        }
        objects
    }

    fn extruder_json(&self) -> Value {
        self.heater_json(&self.extruder)
    }

    pub(super) fn heater_json(&self, heater: &Heater) -> Value {
        json!({
            "temperature": round(heater.reading(), 2),
            "target": heater.target,
            "power": if heater.target > heater.reading() { 1.0 } else { 0.0 },
            "pressure_advance": self.pressure_advance,
            "smooth_time": self.smooth_time,
            "can_extrude": heater.reading() >= MIN_EXTRUDE_TEMPERATURE,
        })
    }

    fn toolhead_json(&self) -> Value {
        let mut toolhead = json!({
            "position": self.rounded_position(),
            "homed_axes": self.homed_axes(),
            "max_accel": self.limits.max_accel,
            "axis_minimum": AXIS_MINIMUM,
            "axis_maximum": AXIS_MAXIMUM,
            "max_velocity": self.limits.max_velocity,
            "square_corner_velocity": self.limits.square_corner_velocity,
            "minimum_cruise_ratio": self.limits.minimum_cruise_ratio,
        });
        if let Some(toolchanger) = &self.toolchanger {
            toolhead["extruder"] = json!(toolchanger.active_extruder_name());
        }
        toolhead
    }

    /// Klipper's `virtual_sdcard` (`klippy/extras/virtual_sdcard.py`, `get_status`). `do_cancel` sets position and
    /// size to 0 and closes the file; `work_handler` closes it at its end and keeps both, and keeps it open after an
    /// error.
    fn virtual_sdcard_json(&self) -> Value {
        let size = self.job.as_ref().map_or(0, |job| job.text.text.len());
        let spot = self.print_spot().map_or(0, |spot| spot.file_position as usize);
        let (is_open, position, size) = match self.print_state {
            PrintState::Standby | PrintState::Cancelled => (false, 0, 0),
            PrintState::Complete => (false, size, size),
            PrintState::Printing | PrintState::Paused | PrintState::Error => (true, spot, size),
        };
        let progress = if size > 0 { position as f64 / size as f64 } else { 0.0 };
        json!({
            "file_path": is_open.then(|| format!("{GCODES_DIRECTORY}/{}", self.filename)),
            "progress": progress,
            "is_active": self.print_state == PrintState::Printing,
            "file_position": position,
            "file_size": size,
        })
    }

    fn print_stats_json(&self) -> Value {
        let (current_layer, total_layer) = self.layers();
        json!({
            "filename": self.filename,
            "total_duration": round(self.total_duration, 2),
            "print_duration": round(self.print_duration, 2),
            "filament_used": round(self.filament_used(), 2),
            "state": self.print_state.as_str(),
            "message": self.message,
            "info": { "current_layer": current_layer, "total_layer": total_layer },
        })
    }
}

fn retraction_json(retraction: Retraction) -> Value {
    json!({
        "retract_length": retraction.retract_length,
        "retract_speed": retraction.retract_speed,
        "unretract_extra_length": retraction.unretract_extra_length,
        "unretract_speed": retraction.unretract_speed,
    })
}

/// A `temperature_sensor` with the lowest and highest reading since Klipper started around its usual value.
fn sensor_status(temperature: f64, usual: f64) -> Value {
    json!({
        "temperature": temperature,
        "measured_min_temp": usual - SENSOR_MEASURED_BELOW,
        "measured_max_temp": usual + SENSOR_MEASURED_ABOVE,
    })
}
