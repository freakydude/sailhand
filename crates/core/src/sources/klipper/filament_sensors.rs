//! Klipper's filament sensors (`filament_switch_sensor`, `filament_motion_sensor`). Which of them belong to the
//! printer and which to an MMU is decided in [`crate::domain::filament`].

use super::status::label;
use crate::sources::fields::{flag, section};
use crate::sources::objects::ObjectStore;

/// Who created a sensor, which decides what switching it off means (`docs/multi-tool.md`, "Functions that can be
/// switched"). Klipper's own section in `configfile.settings` states it: a sensor with one is Klipper's, one without
/// was created by a plugin (Happy Hare, AFC) with `add_object`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SensorOwner {
    Klipper,
    /// Also the value while the configuration is not known yet: nothing is claimed for Klipper.
    #[default]
    Plugin,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct FilamentSensor {
    /// The Klipper object, `filament_switch_sensor runout`.
    pub object: String,
    pub label: String,
    pub enabled: bool,
    pub detected: bool,
    pub owner: SensorOwner,
}

impl FilamentSensor {
    /// The object without its kind; `SET_FILAMENT_SENSOR` takes only its last word (`commands::set_filament_sensor`).
    pub fn name(&self) -> &str {
        self.object.split_once(' ').map_or(&self.object, |(_, name)| name)
    }

    /// Switched on and without filament: Klipper's runout (a sensor switched off reports nothing).
    pub fn reports_runout(&self) -> bool {
        self.enabled && !self.detected
    }
}

pub(super) fn is_filament_sensor(kind: &str) -> bool {
    matches!(kind, "filament_switch_sensor" | "filament_motion_sensor")
}

pub(super) fn read_filament_sensors(store: &ObjectStore) -> Vec<FilamentSensor> {
    let settings = store.object("configfile").and_then(|configfile| configfile.get("settings"));
    store
        .names()
        .filter(|name| name.split_once(' ').is_some_and(|(kind, _)| is_filament_sensor(kind)))
        .filter_map(|name| {
            let has_section = settings.and_then(|settings| section(settings, "", name)).is_some();
            store.object(name).map(|value| FilamentSensor {
                object: name.to_owned(),
                label: label(name),
                enabled: flag(value, "enabled"),
                detected: flag(value, "filament_detected"),
                owner: if has_section { SensorOwner::Klipper } else { SensorOwner::Plugin },
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn store(status: serde_json::Value) -> ObjectStore {
        let mut store = ObjectStore::default();
        store.replace(&status);
        store
    }

    /// Verified read-only on a Sidewinder (`runout` has a section) and a Voron with Happy Hare (none has one).
    #[test]
    fn a_section_of_its_own_makes_a_sensor_klippers() {
        let store = store(json!({
            "filament_switch_sensor runout": { "enabled": true, "filament_detected": true },
            "filament_switch_sensor Toolhead": { "enabled": false, "filament_detected": false },
            "filament_switch_sensor mmu_entry_0": { "enabled": true, "filament_detected": false },
            "configfile": { "settings": {
                "filament_switch_sensor runout": { "pause_on_runout": true },
                "filament_switch_sensor toolhead": { "switch_pin": "PA1" },
            } },
        }));

        let owners: Vec<(String, SensorOwner)> =
            read_filament_sensors(&store).into_iter().map(|sensor| (sensor.label, sensor.owner)).collect();

        assert_eq!(
            owners,
            [
                ("Toolhead".into(), SensorOwner::Klipper),
                ("Mmu Entry 0".into(), SensorOwner::Plugin),
                ("Runout".into(), SensorOwner::Klipper),
            ]
        );
    }

    #[test]
    fn without_the_configuration_no_sensor_is_klippers() {
        let store = store(json!({ "filament_switch_sensor runout": { "enabled": true } }));

        assert!(read_filament_sensors(&store).iter().all(|sensor| sensor.owner == SensorOwner::Plugin));
    }

    #[test]
    fn the_name_of_a_sensor_leaves_out_its_kind() {
        let sensor = FilamentSensor { object: "filament_motion_sensor unit0:mmu_exit_1".into(), ..Default::default() };

        assert_eq!(sensor.name(), "unit0:mmu_exit_1");
    }
}
