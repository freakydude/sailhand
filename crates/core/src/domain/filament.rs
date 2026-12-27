//! Filament on this printer: what Load and Unload run, and which filament sensors belong to the printer rather
//! than to Happy Hare.

use super::load_path;
use crate::sources::afc::{self, AfcSensorSite, AfcStatus};
use crate::sources::happy_hare::is_shown_by_mmu;
use crate::sources::klipper::{FilamentSensor, SensorOwner};
use crate::sources::macro_conventions::FilamentMacros;
use crate::sources::{PrinterStatus, Sources};

/// Where Load and Unload come from, see [`handling`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilamentHandling {
    Mmu,
    Macros(FilamentMacros),
    None,
}

/// Happy Hare while it has the say, otherwise the macros `LOAD_FILAMENT` and `UNLOAD_FILAMENT` (as KlipperScreen
/// does), otherwise nothing. There is no generic fallback: the sequence depends on the length of the bowden tube and
/// the temperatures of the machine.
pub fn handling(sources: &Sources, status: &PrinterStatus) -> FilamentHandling {
    if status.happy_hare().is_some() {
        return FilamentHandling::Mmu;
    }
    sources.filament_macros.map_or(FilamentHandling::None, FilamentHandling::Macros)
}

/// The filament sensors of the printer itself: every sensor that has a section of its own in Klipper's configuration,
/// whatever its name. Of the others, the ones Happy Hare (while in charge) and AFC create belong to their load paths
/// (`load_path`, [`path_sensor_groups`]) and AFC's virtual switches belong to its Service tab; the rest stay, and so do
/// Happy Hare's toolhead sensors that no head can claim.
pub fn printer_sensors(status: &PrinterStatus) -> impl Iterator<Item = &FilamentSensor> {
    status
        .filament_sensors
        .iter()
        .filter(move |sensor| sensor.owner == SensorOwner::Klipper || plugin_site(status, sensor).is_none())
        .filter(move |sensor| !is_afc_virtual_switch(status, sensor))
}

/// One of the printer's own filament sensors reports a runout.
pub fn printer_runout(status: &PrinterStatus) -> bool {
    printer_sensors(status).any(FilamentSensor::reports_runout)
}

/// The virtual switches AFC creates without a section of its own: `quiet_mode` (`show_quiet_mode`, `AFC.py` L455-458
/// at 5ea84ea) mirrors `quiet_mode` and `virtual_bypass` (L447-452) is the bypass; AFC's Service tab switches both, so
/// they are no filament sensors.
const AFC_VIRTUAL_SWITCHES: [&str; 2] = ["quiet_mode", afc::VIRTUAL_BYPASS];

fn is_afc_virtual_switch(status: &PrinterStatus, sensor: &FilamentSensor) -> bool {
    status.afc.is_some() && sensor.owner == SensorOwner::Plugin && AFC_VIRTUAL_SWITCHES.contains(&sensor.name())
}

/// Where a plugin's sensor sits, which decides the card it is listed on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SensorPlace {
    /// At the head: before and after the extruder gears.
    Toolhead,
    /// The sync-feedback buffer on the way.
    Buffer,
    /// Shared by the lanes of a unit: Happy Hare's shared exit, AFC's hub.
    Unit,
    /// A gate of Happy Hare: entry and exit.
    Gates,
    /// A lane of AFC: prep and load.
    Lanes,
}

/// The sensors of one place; each row is one thing with up to two sensors that are listed side by side.
#[derive(Debug, Clone, PartialEq)]
pub struct SensorGroup<'a> {
    pub place: SensorPlace,
    pub rows: Vec<Vec<&'a FilamentSensor>>,
}

/// The sensors Happy Hare and AFC create, grouped by where they sit in the load path (toolhead, buffer, unit, gates or
/// lanes, in this order; a place without sensors is left out), the places a sensor can be switched off at.
pub fn path_sensor_groups(status: &PrinterStatus) -> Vec<SensorGroup<'_>> {
    let sites: Vec<(&FilamentSensor, Site)> = status
        .filament_sensors
        .iter()
        .filter(|sensor| sensor.owner == SensorOwner::Plugin)
        .filter_map(|sensor| plugin_site(status, sensor).map(|site| (sensor, site)))
        .collect();
    let mut groups = Vec::new();
    for place in [SensorPlace::Toolhead, SensorPlace::Buffer, SensorPlace::Unit, SensorPlace::Gates, SensorPlace::Lanes]
    {
        let mut pending: Vec<PendingRow> = Vec::new();
        for (sensor, site) in sites.iter().filter(|(_, site)| site.place == place) {
            match pending.iter_mut().find(|row| row.1 == site.row) {
                Some(row) => row.2.push((site.slot, *sensor)),
                None => pending.push((site.order, site.row.clone(), vec![(site.slot, *sensor)])),
            }
        }
        pending.sort_by_key(|row| row.0);
        let rows: Vec<Vec<&FilamentSensor>> = pending
            .into_iter()
            .map(|(_, _, mut row)| {
                row.sort_by_key(|(slot, _)| *slot);
                row.into_iter().map(|(_, sensor)| sensor).collect()
            })
            .collect();
        if !rows.is_empty() {
            groups.push(SensorGroup { place, rows });
        }
    }
    groups
}

/// A row being collected: its order, the key of its partner sensors and the sensors with their slots.
type PendingRow<'a> = (usize, String, Vec<(usize, &'a FilamentSensor)>);

/// The place of a plugin's sensor: the row it shares with its partner, the row's order and the sensor's slot in it.
struct Site {
    place: SensorPlace,
    row: String,
    order: usize,
    slot: usize,
}

impl Site {
    fn new(place: SensorPlace, row: impl Into<String>, order: usize, slot: usize) -> Self {
        Self { place, row: row.into(), order, slot }
    }
}

/// Where Happy Hare or AFC put the sensor; `None` for a sensor that neither created.
fn plugin_site(status: &PrinterStatus, sensor: &FilamentSensor) -> Option<Site> {
    let by_mmu = status
        .happy_hare()
        .filter(|mmu| is_shown_by_mmu(&sensor.object) && !load_path::is_untied_toolhead_sensor(mmu, &sensor.object));
    if by_mmu.is_some() {
        return Some(happy_hare_site(sensor.name()));
    }
    afc_site(status.afc.as_ref()?, sensor.name())
}

/// Happy Hare names its sensors `[<unit>:]<sensor>`, the owner only with several units. The same sensor of different
/// owners is a row of its own.
fn happy_hare_site(name: &str) -> Site {
    let (owner, sensor) = name.rsplit_once(':').unwrap_or(("", name));
    let numbered = |prefix: &str| sensor.strip_prefix(prefix).and_then(|gate| gate.parse::<usize>().ok());
    match sensor {
        "extruder" => Site::new(SensorPlace::Toolhead, owner, 0, 0),
        "toolhead" => Site::new(SensorPlace::Toolhead, owner, 0, 1),
        "filament_compression" => Site::new(SensorPlace::Buffer, owner, 0, 0),
        "filament_tension" => Site::new(SensorPlace::Buffer, owner, 0, 1),
        "filament_proportional" => Site::new(SensorPlace::Buffer, format!("{owner}/{sensor}"), 1, 0),
        _ => match (numbered("mmu_entry_"), numbered("mmu_exit_")) {
            (Some(gate), _) => Site::new(SensorPlace::Gates, gate.to_string(), gate, 0),
            (_, Some(gate)) => Site::new(SensorPlace::Gates, gate.to_string(), gate, 1),
            _ => Site::new(SensorPlace::Unit, name, 0, 0),
        },
    }
}

fn afc_site(afc: &AfcStatus, name: &str) -> Option<Site> {
    Some(match afc.sensor_site(name)? {
        AfcSensorSite::Lane { index, exit } => {
            Site::new(SensorPlace::Lanes, index.to_string(), index, usize::from(exit))
        }
        AfcSensorSite::Hub(hub) => Site::new(SensorPlace::Unit, hub, 0, 0),
        AfcSensorSite::Buffer { name, compressed } => Site::new(SensorPlace::Buffer, name, 0, usize::from(compressed)),
        AfcSensorSite::Toolhead { extruder, end } => Site::new(SensorPlace::Toolhead, extruder, 0, usize::from(end)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sources::afc::AfcLane;
    use crate::sources::happy_hare::MmuStatus;
    use std::assert_matches;

    fn happy_hare(enabled: bool, version: &str) -> MmuStatus {
        MmuStatus { enabled, version: version.into(), ..MmuStatus::default() }
    }

    fn status_with(mmu: Option<MmuStatus>) -> PrinterStatus {
        let sensor = |object: &str| FilamentSensor { object: object.into(), ..FilamentSensor::default() };
        PrinterStatus {
            mmu,
            filament_sensors: vec![
                sensor("filament_switch_sensor mmu_gate_0"),
                sensor("filament_switch_sensor toolhead"),
                sensor("filament_switch_sensor spool_runout"),
            ],
            ..PrinterStatus::default()
        }
    }

    #[test]
    fn load_and_unload_prefer_happy_hare_then_macros() {
        let macros =
            Sources { filament_macros: Some(FilamentMacros { load: true, unload: false }), ..Sources::default() };

        assert_eq!(handling(&macros, &status_with(Some(happy_hare(true, "4.1.0")))), FilamentHandling::Mmu);
        assert_eq!(
            handling(&macros, &status_with(None)),
            FilamentHandling::Macros(FilamentMacros { load: true, unload: false })
        );
        assert_eq!(handling(&Sources::default(), &status_with(None)), FilamentHandling::None);
    }

    #[test]
    fn a_disabled_or_too_old_happy_hare_leaves_loading_to_the_macros() {
        let macros =
            Sources { filament_macros: Some(FilamentMacros { load: true, unload: true }), ..Sources::default() };

        for mmu in [happy_hare(false, "4.1.0"), happy_hare(true, "4.0.2")] {
            assert_matches!(handling(&macros, &status_with(Some(mmu))), FilamentHandling::Macros(_));
        }
    }

    #[test]
    fn happy_hare_keeps_its_own_sensors() {
        let names = |status: &PrinterStatus| -> Vec<String> {
            printer_sensors(status).map(|sensor| sensor.object.clone()).collect()
        };

        assert_eq!(names(&status_with(Some(happy_hare(true, "4.1.0")))), ["filament_switch_sensor spool_runout"]);
        assert_eq!(names(&status_with(Some(happy_hare(false, "4.1.0")))).len(), 3);
        assert_eq!(names(&status_with(None)).len(), 3);
    }

    /// AFC's switches belong to its lanes, hub, buffer and toolhead; a sensor of the printer stays.
    #[test]
    fn afc_keeps_its_own_sensors() {
        use crate::sources::afc::{AfcBuffer, AfcExtruder, AfcHub, AfcLane, AfcStatus};
        let afc = AfcStatus {
            lanes: vec![AfcLane { name: "lane1".into(), ..AfcLane::default() }],
            hubs: vec![AfcHub { name: "Turtle_1".into(), switch: Some(false) }],
            buffers: vec![AfcBuffer { name: "TN".into(), ..AfcBuffer::default() }],
            extruders: vec![AfcExtruder { name: "extruder".into(), ..AfcExtruder::default() }],
            ..AfcStatus::default()
        };
        let sensor = |name: &str| FilamentSensor {
            object: format!("filament_switch_sensor {name}"),
            ..FilamentSensor::default()
        };
        let names = ["lane1_prep", "lane1_load", "Turtle_1_Hub", "TN_expanded", "extruder_tool_end", "lane1_runout"];
        let status = PrinterStatus {
            afc: Some(afc),
            filament_sensors: names.into_iter().map(sensor).collect(),
            ..PrinterStatus::default()
        };

        let left: Vec<&str> = printer_sensors(&status).map(|sensor| sensor.object.as_str()).collect();

        assert_eq!(left, ["filament_switch_sensor lane1_runout"]);
    }

    /// AFC's virtual `quiet_mode` and `virtual_bypass` sensors live on AFC's Service tab; sensors of those names
    /// without AFC stay, and so does a hardware `bypass` sensor (a section of its own).
    #[test]
    fn afcs_virtual_switches_are_no_filament_sensors() {
        let mut sensors = ["quiet_mode", "virtual_bypass", "bypass"].map(plugin_sensor).to_vec();
        sensors[2].owner = SensorOwner::Klipper;
        let with_afc = PrinterStatus {
            afc: Some(AfcStatus::default()),
            filament_sensors: sensors.clone(),
            ..PrinterStatus::default()
        };
        let without_afc = PrinterStatus { filament_sensors: sensors, ..PrinterStatus::default() };

        assert_eq!(names(&with_afc), ["filament_switch_sensor bypass"]);
        assert_eq!(names(&without_afc).len(), 3);
    }

    fn plugin_sensor(name: &str) -> FilamentSensor {
        FilamentSensor { object: format!("filament_switch_sensor {name}"), enabled: true, ..FilamentSensor::default() }
    }

    fn objects(sensors: &[&FilamentSensor]) -> Vec<String> {
        sensors.iter().map(|sensor| sensor.name().to_owned()).collect()
    }

    /// A section of its own makes a sensor Klipper's, also where its name is one Happy Hare or AFC uses.
    #[test]
    fn a_sensor_with_a_section_of_its_own_stays_on_the_printer_whatever_its_name() {
        let klipper = |name: &str| FilamentSensor { owner: SensorOwner::Klipper, ..plugin_sensor(name) };
        let status = PrinterStatus {
            mmu: Some(happy_hare(true, "4.1.0")),
            afc: Some(AfcStatus {
                lanes: vec![AfcLane { name: "lane1".into(), ..AfcLane::default() }],
                ..AfcStatus::default()
            }),
            filament_sensors: vec![klipper("toolhead"), klipper("lane1_prep"), plugin_sensor("mmu_entry_0")],
            ..PrinterStatus::default()
        };

        assert_eq!(names(&status), ["filament_switch_sensor toolhead", "filament_switch_sensor lane1_prep"]);
        assert_eq!(path_sensor_groups(&status).len(), 1);
    }

    fn names(status: &PrinterStatus) -> Vec<String> {
        printer_sensors(status).map(|sensor| sensor.object.clone()).collect()
    }

    #[test]
    fn happy_hares_sensors_are_grouped_by_place_with_a_gates_sides_in_one_row() {
        let status = PrinterStatus {
            mmu: Some(happy_hare(true, "4.1.0")),
            filament_sensors: [
                "mmu_exit_1",
                "toolhead",
                "mmu_entry_1",
                "mmu_entry_0",
                "filament_tension",
                "mmu_shared_exit",
                "extruder",
                "filament_compression",
                "mmu_exit_0",
                "runout",
            ]
            .map(plugin_sensor)
            .to_vec(),
            ..PrinterStatus::default()
        };

        let groups: Vec<(SensorPlace, Vec<Vec<String>>)> = path_sensor_groups(&status)
            .into_iter()
            .map(|group| (group.place, group.rows.iter().map(|row| objects(row)).collect()))
            .collect();

        let row = |names: &[&str]| names.iter().map(|name| name.to_string()).collect::<Vec<_>>();
        assert_eq!(
            groups,
            [
                (SensorPlace::Toolhead, vec![row(&["extruder", "toolhead"])]),
                (SensorPlace::Buffer, vec![row(&["filament_compression", "filament_tension"])]),
                (SensorPlace::Unit, vec![row(&["mmu_shared_exit"])]),
                (SensorPlace::Gates, vec![row(&["mmu_entry_0", "mmu_exit_0"]), row(&["mmu_entry_1", "mmu_exit_1"])]),
            ]
        );
    }

    #[test]
    fn afcs_sensors_are_grouped_by_lane_hub_buffer_and_toolhead() {
        use crate::sources::afc::{AfcBuffer, AfcExtruder, AfcHub};
        let lane = |name: &str| AfcLane { name: name.into(), ..AfcLane::default() };
        let status = PrinterStatus {
            afc: Some(AfcStatus {
                lanes: vec![lane("lane1"), lane("lane2")],
                hubs: vec![AfcHub { name: "Turtle_1".into(), switch: None }],
                buffers: vec![AfcBuffer { name: "TN".into(), ..AfcBuffer::default() }],
                extruders: vec![AfcExtruder { name: "extruder".into(), ..AfcExtruder::default() }],
                ..AfcStatus::default()
            }),
            filament_sensors: [
                "lane2_load",
                "lane2_prep",
                "extruder_tool_end",
                "Turtle_1_Hub",
                "lane1_prep",
                "TN_compressed",
                "TN_expanded",
                "extruder_tool_start",
                "lane1_runout",
            ]
            .map(plugin_sensor)
            .to_vec(),
            ..PrinterStatus::default()
        };

        let groups = path_sensor_groups(&status);

        let places: Vec<SensorPlace> = groups.iter().map(|group| group.place).collect();
        assert_eq!(places, [SensorPlace::Toolhead, SensorPlace::Buffer, SensorPlace::Unit, SensorPlace::Lanes]);
        assert_eq!(objects(&groups[0].rows[0]), ["extruder_tool_start", "extruder_tool_end"]);
        assert_eq!(objects(&groups[1].rows[0]), ["TN_expanded", "TN_compressed"]);
        assert_eq!(objects(&groups[3].rows[0]), ["lane1_prep"]);
        assert_eq!(objects(&groups[3].rows[1]), ["lane2_prep", "lane2_load"]);
        assert_eq!(names(&status), ["filament_switch_sensor lane1_runout"]);
    }

    #[test]
    fn without_a_plugin_no_sensor_is_grouped() {
        assert!(path_sensor_groups(&status_with(None)).is_empty());
    }
}
