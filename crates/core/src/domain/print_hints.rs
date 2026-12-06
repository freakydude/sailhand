//! What the file asks of the machine itself, besides the filament: the nozzle diameter of the slicer against the
//! nozzle of the extruder that prints it, and the first layer temperatures against the limits (`max_temp`) of the
//! heaters. Only hints: Klipper refuses a target above `max_temp` anyway, we point it out before the start. A fact one
//! side does not have is not compared.

use super::filament_match::ToolMatch;
use super::machine_tree::Lane;
use crate::sources::PrinterStatus;
use crate::sources::klipper::{BED_HEATER, NOZZLE_HEATER};
use crate::sources::moonraker_server::files::FileMetadata;

/// Diameters closer than this (mm) are the same nozzle; slicers and Klipper write 0.4, 0.40 and 0.400.
const DIAMETER_TOLERANCE_MM: f64 = 0.005;

/// One thing of the file that does not fit the machine.
#[derive(Debug, Clone, PartialEq)]
pub enum PrintHint {
    /// The slicer planned for another nozzle than the one of `extruders` (all with the same nozzle, in tool order).
    NozzleDiameter { extruders: Vec<String>, file: f64, printer: f64 },
    /// The first layer temperature of the nozzle is above `max_temp` of `extruders` (all with the same maximum).
    NozzleTemperature { extruders: Vec<String>, file: f64, max: f64 },
    /// The first layer temperature of the bed is above `max_temp` of the bed heater.
    BedTemperature { file: f64, max: f64 },
}

/// The extruders a file prints with.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FileExtruders {
    /// Those of the tools of the file, each once in tool order.
    pub all: Vec<String>,
    /// That of tool 0, if the file uses it: Moonraker's `first_layer_extr_temp` is the temperature of the slicer's
    /// first extruder (moonraker/components/file_manager/metadata.py: PrusaSlicer, SuperSlicer and OrcaSlicer take the
    /// first entry of the list per extruder, IdeaMaker `M109 T0`, Cura the first `M109` of the header).
    pub tool_zero: Option<String>,
}

/// The extruders of the file's tools: the nozzle of the gate (Happy Hare) or of the lane mapped to the tool, else
/// Klipper's `extruder`.
pub fn file_extruders(matches: &[ToolMatch], lanes: &[Lane]) -> FileExtruders {
    let mut extruders = FileExtruders::default();
    for found in matches {
        let lane = lanes.iter().find(|lane| match found.gate {
            Some(gate) => lane.gate == Some(gate),
            None => lane.tool == Some(found.request.tool),
        });
        let extruder = lane.map_or(NOZZLE_HEATER, |lane| lane.extruder.as_str());
        if found.request.tool == 0 {
            extruders.tool_zero = Some(extruder.to_owned());
        }
        if !extruders.all.iter().any(|known| known == extruder) {
            extruders.all.push(extruder.to_owned());
        }
    }
    extruders
}

/// The hints of `metadata` for the printer. Empty when everything fits or nothing can be compared.
pub fn print_hints(metadata: &FileMetadata, status: &PrinterStatus, extruders: &FileExtruders) -> Vec<PrintHint> {
    let mut hints = Vec::new();
    let file_diameter = metadata.nozzle_diameter.filter(|diameter| *diameter > 0.0);
    for extruder in &extruders.all {
        let Some(heater) = status.heater(extruder) else { continue };
        if let (Some(file), Some(printer)) = (file_diameter, heater.nozzle_diameter)
            && (file - printer).abs() > DIAMETER_TOLERANCE_MM
        {
            add(&mut hints, PrintHint::NozzleDiameter { extruders: vec![extruder.clone()], file, printer });
        }
    }
    let file_nozzle_temp = metadata.first_layer_extr_temp.filter(|degrees| *degrees > 0.0);
    let tool_zero_max =
        extruders.tool_zero.as_deref().and_then(|extruder| Some((extruder, status.heater(extruder)?.max_temp?)));
    if let (Some(file), Some((extruder, max))) = (file_nozzle_temp, tool_zero_max)
        && file > max
    {
        hints.push(PrintHint::NozzleTemperature { extruders: vec![extruder.to_owned()], file, max });
    }
    let bed_max = status.heater(BED_HEATER).and_then(|heater| heater.max_temp);
    if let (Some(file), Some(max)) = (metadata.first_layer_bed_temp.filter(|degrees| *degrees > 0.0), bed_max)
        && file > max
    {
        hints.push(PrintHint::BedTemperature { file, max });
    }
    hints
}

/// Adds a nozzle hint, or its extruder to one that says the same for another extruder: one line per statement.
fn add(hints: &mut Vec<PrintHint>, hint: PrintHint) {
    let same = hints.iter_mut().find_map(|known| match (known, &hint) {
        (
            PrintHint::NozzleDiameter { extruders, file, printer },
            PrintHint::NozzleDiameter { file: new_file, printer: new_printer, .. },
        ) if file == new_file && printer == new_printer => Some(extruders),
        (
            PrintHint::NozzleTemperature { extruders, file, max },
            PrintHint::NozzleTemperature { file: new_file, max: new_max, .. },
        ) if file == new_file && max == new_max => Some(extruders),
        _ => None,
    });
    match (same, hint) {
        (
            Some(extruders),
            PrintHint::NozzleDiameter { extruders: new, .. } | PrintHint::NozzleTemperature { extruders: new, .. },
        ) => {
            extruders.extend(new);
        }
        (_, hint) => hints.push(hint),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sources::klipper::Heater;

    fn nozzle(object: &str, diameter: Option<f64>, max_temp: Option<f64>) -> Heater {
        Heater { object: object.into(), nozzle_diameter: diameter, max_temp, ..Heater::default() }
    }

    fn printer(heaters: Vec<Heater>) -> PrinterStatus {
        PrinterStatus { heaters, ..PrinterStatus::default() }
    }

    fn file(nozzle: Option<f64>, extruder_temp: Option<f64>, bed_temp: Option<f64>) -> FileMetadata {
        FileMetadata {
            nozzle_diameter: nozzle,
            first_layer_extr_temp: extruder_temp,
            first_layer_bed_temp: bed_temp,
            ..FileMetadata::default()
        }
    }

    fn standard_printer() -> PrinterStatus {
        printer(vec![
            nozzle("extruder", Some(0.4), Some(300.0)),
            Heater { object: "heater_bed".into(), max_temp: Some(120.0), ..Heater::default() },
        ])
    }

    fn main_extruder() -> FileExtruders {
        FileExtruders { all: vec!["extruder".to_owned()], tool_zero: Some("extruder".to_owned()) }
    }

    fn two_extruders() -> FileExtruders {
        FileExtruders {
            all: vec!["extruder".to_owned(), "extruder1".to_owned()],
            tool_zero: Some("extruder".to_owned()),
        }
    }

    #[test]
    fn a_file_that_fits_has_no_hints() {
        let hints = print_hints(&file(Some(0.4), Some(215.0), Some(60.0)), &standard_printer(), &main_extruder());
        assert_eq!(hints, []);
    }

    #[test]
    fn another_nozzle_diameter_is_a_hint() {
        let hints = print_hints(&file(Some(0.6), None, None), &standard_printer(), &main_extruder());
        assert_eq!(hints, [PrintHint::NozzleDiameter { extruders: vec!["extruder".into()], file: 0.6, printer: 0.4 }]);
    }

    #[test]
    fn a_rounding_difference_of_the_diameter_is_the_same_nozzle() {
        let hints = print_hints(&file(Some(0.4000001), None, None), &standard_printer(), &main_extruder());
        assert_eq!(hints, []);
    }

    #[test]
    fn temperatures_above_the_limits_are_hints_and_the_limit_itself_is_not() {
        let hot = print_hints(&file(None, Some(310.0), Some(130.0)), &standard_printer(), &main_extruder());
        assert_eq!(
            hot,
            [
                PrintHint::NozzleTemperature { extruders: vec!["extruder".into()], file: 310.0, max: 300.0 },
                PrintHint::BedTemperature { file: 130.0, max: 120.0 },
            ]
        );
        assert_eq!(print_hints(&file(None, Some(300.0), Some(120.0)), &standard_printer(), &main_extruder()), []);
    }

    #[test]
    fn what_a_side_does_not_have_is_not_compared() {
        let unknown =
            printer(vec![nozzle("extruder", None, None), Heater { object: "heater_bed".into(), ..Heater::default() }]);
        assert_eq!(print_hints(&file(Some(0.6), Some(999.0), Some(999.0)), &unknown, &main_extruder()), []);
        assert_eq!(print_hints(&file(None, Some(0.0), Some(0.0)), &standard_printer(), &main_extruder()), []);
        assert_eq!(print_hints(&file(Some(0.6), None, None), &PrinterStatus::default(), &main_extruder()), []);
    }

    #[test]
    fn each_extruder_of_the_file_is_compared_with_its_own_nozzle() {
        let status = printer(vec![nozzle("extruder", Some(0.4), None), nozzle("extruder1", Some(0.6), None)]);
        let hints = print_hints(&file(Some(0.4), None, None), &status, &two_extruders());
        assert_eq!(hints, [PrintHint::NozzleDiameter { extruders: vec!["extruder1".into()], file: 0.4, printer: 0.6 }]);
    }

    #[test]
    fn the_same_statement_for_several_extruders_is_one_hint() {
        let status =
            printer(vec![nozzle("extruder", Some(0.4), Some(300.0)), nozzle("extruder1", Some(0.4), Some(300.0))]);

        let hints = print_hints(&file(Some(0.6), None, None), &status, &two_extruders());

        assert_eq!(hints, [PrintHint::NozzleDiameter { extruders: two_extruders().all, file: 0.6, printer: 0.4 }]);
    }

    #[test]
    fn the_first_layer_temperature_is_compared_with_the_extruder_of_tool_zero_only() {
        let status = printer(vec![nozzle("extruder", None, Some(300.0)), nozzle("extruder1", None, Some(260.0))]);
        let hot = file(None, Some(280.0), None);

        assert_eq!(print_hints(&hot, &status, &two_extruders()), [], "extruder1 prints another filament");
        let swapped = FileExtruders { tool_zero: Some("extruder1".into()), ..two_extruders() };
        assert_eq!(
            print_hints(&hot, &status, &swapped),
            [PrintHint::NozzleTemperature { extruders: vec!["extruder1".into()], file: 280.0, max: 260.0 }]
        );
        let without_tool_zero = FileExtruders { tool_zero: None, ..two_extruders() };
        assert_eq!(print_hints(&file(None, Some(999.0), None), &status, &without_tool_zero), []);
    }
}
