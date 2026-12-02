//! The filament sensors of Happy Hare and AFC for Changer › Sensors: one list of rows per place, which is one card.

use crate::items::{path_sensor_rows, replace_rows};
use crate::{PathSensorRow, Printer};
use sailhand_core::domain::filament::{SensorGroup, SensorPlace};
use slint::{ModelRc, VecModel};
use std::rc::Rc;

#[derive(Default)]
pub(crate) struct PathSensorsView {
    toolhead: Rc<VecModel<PathSensorRow>>,
    buffer: Rc<VecModel<PathSensorRow>>,
    unit: Rc<VecModel<PathSensorRow>>,
    gates: Rc<VecModel<PathSensorRow>>,
    lanes: Rc<VecModel<PathSensorRow>>,
}

impl PathSensorsView {
    pub(crate) fn bind(&self, printer: &Printer) {
        printer.set_path_sensors_toolhead(ModelRc::from(self.toolhead.clone()));
        printer.set_path_sensors_buffer(ModelRc::from(self.buffer.clone()));
        printer.set_path_sensors_unit(ModelRc::from(self.unit.clone()));
        printer.set_path_sensors_gates(ModelRc::from(self.gates.clone()));
        printer.set_path_sensors_lanes(ModelRc::from(self.lanes.clone()));
    }

    /// A place without sensors in `groups` is emptied.
    pub(crate) fn show(&self, groups: &[SensorGroup]) {
        let places = [
            (SensorPlace::Toolhead, &self.toolhead),
            (SensorPlace::Buffer, &self.buffer),
            (SensorPlace::Unit, &self.unit),
            (SensorPlace::Gates, &self.gates),
            (SensorPlace::Lanes, &self.lanes),
        ];
        for (place, model) in places {
            let rows = groups.iter().find(|group| group.place == place).map(path_sensor_rows).unwrap_or_default();
            replace_rows(model, rows);
        }
    }
}
