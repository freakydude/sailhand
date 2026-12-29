//! The demo prints as G-code text: what the file list measures, a download serves and the simulated print follows.
//! In OrcaSlicer's and Cura's form, as far as Sailhand's reader (`sources/gcode_file/`) reads it. Sizes and shapes are
//! made up. Each text is generated once per process, when it is first needed.

use crate::files::LAYER_HEIGHT;
use crate::print_objects::{PRINT_OBJECTS, PrintObject};
use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI, TAU};
use std::fmt::Write;
use std::ops::Range;
use std::sync::LazyLock;

/// Layers of the demo files, the same as their metadata names.
pub const BOAT_LAYERS: u32 = 250;
pub const LONG_JOB_LAYERS: u32 = 600;
pub const CUBE_LAYERS: u32 = 100;
pub const UNREAD_LAYERS: u32 = 30;

/// In mm: for the 0.4 mm nozzle and for the 0.6 mm one the long job is sliced for.
const LINE_WIDTH: f64 = 0.45;
const WIDE_LINE_WIDTH: f64 = 0.65;
const SPARSE_SPACING: f64 = 4.0;
const SUPPORT_SPACING: f64 = 2.5;
const FILAMENT_AREA: f64 = PI * 0.875 * 0.875;
const RETRACTION: f64 = 0.8;

type Point = [f64; 2];

pub struct PrintText {
    pub text: String,
    /// The extruding moves of the layers, in the order of the file.
    strokes: Vec<Stroke>,
    /// The `strokes` of each layer.
    layers: Vec<Range<usize>>,
}

struct Stroke {
    /// Offset in the file after the command.
    end: u32,
    from: [f32; 2],
    to: [f32; 2],
}

/// Short: the text has megabytes.
impl std::fmt::Debug for PrintText {
    fn fmt(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
        formatter.debug_struct("PrintText").field("bytes", &self.text.len()).finish_non_exhaustive()
    }
}

/// Where a print is: the offset after the command being printed and the nozzle on its line.
pub struct Spot {
    pub file_position: u32,
    pub point: Point,
}

impl PrintText {
    /// Where the print is after `share` (0 to 1) of the `layer` (from 1).
    pub fn spot(&self, layer: u32, share: f64) -> Spot {
        let index = (layer.max(1) as usize - 1).min(self.layers.len() - 1);
        let strokes = &self.strokes[self.layers[index].clone()];
        let along = share.clamp(0.0, 1.0) * strokes.len() as f64;
        let current = (along as usize).min(strokes.len() - 1);
        let done = (along - current as f64).clamp(0.0, 1.0);
        let stroke = &strokes[current];
        let point = [0, 1].map(|axis| {
            let from = f64::from(stroke.from[axis]);
            from + (f64::from(stroke.to[axis]) - from) * done
        });
        Spot { file_position: stroke.end, point }
    }
}

/// Puts a text together from the lines of a file and remembers its extruding moves.
#[derive(Default)]
pub struct TextBuilder {
    text: String,
    strokes: Vec<Stroke>,
    layer_starts: Vec<usize>,
    nozzle: Point,
}

impl TextBuilder {
    pub fn start_layer(&mut self) {
        self.layer_starts.push(self.strokes.len());
    }

    /// Adds a line that moves the nozzle along the given axes.
    pub fn push(&mut self, line: &str, to: [Option<f64>; 2], extrudes: bool) {
        self.text.push_str(line);
        let from = self.nozzle;
        self.nozzle = [0, 1].map(|axis| to[axis].unwrap_or(from[axis]));
        if extrudes && self.nozzle != from {
            let end = u32::try_from(self.text.len()).unwrap_or(u32::MAX);
            let [from, to] = [from, self.nozzle].map(|point| point.map(|value| value as f32));
            self.strokes.push(Stroke { end, from, to });
        }
    }

    pub fn finish(self) -> PrintText {
        let ends = self.layer_starts.iter().skip(1).copied().chain([self.strokes.len()]);
        let layers = self.layer_starts.iter().copied().zip(ends).map(|(start, end)| start..end).collect();
        PrintText { text: self.text, strokes: self.strokes, layers }
    }
}

/// The text of a demo file; any other name gets the short one of `unread.gcode`.
pub fn of(path: &str) -> &'static PrintText {
    static BENCHY: LazyLock<PrintText> = LazyLock::new(|| boats(BOAT_LAYERS));
    static LONG_JOB: LazyLock<PrintText> = LazyLock::new(long_job);
    static CUBE: LazyLock<PrintText> = LazyLock::new(cube);
    static UNREAD: LazyLock<PrintText> = LazyLock::new(|| boats(UNREAD_LAYERS));
    match path {
        "benchy.gcode" => &BENCHY,
        "long_job.gcode" => &LONG_JOB,
        "calibration_cube.gcode" => &CUBE,
        _ => &UNREAD,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Slicer {
    Orca,
    Cura,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Feature {
    Skirt,
    InnerWall,
    OuterWall,
    SolidInfill,
    SparseInfill,
    Support,
    SupportInterface,
    PrimeTower,
}

impl Slicer {
    /// The names after `;TYPE:` (Sailhand's `dialect/{orca,cura}.rs`).
    fn type_name(self, feature: Feature) -> &'static str {
        let [orca, cura] = match feature {
            Feature::Skirt => ["Skirt", "SKIRT"],
            Feature::InnerWall => ["Inner wall", "WALL-INNER"],
            Feature::OuterWall => ["Outer wall", "WALL-OUTER"],
            Feature::SolidInfill => ["Internal solid infill", "SKIN"],
            Feature::SparseInfill => ["Sparse infill", "FILL"],
            Feature::Support => ["Support", "SUPPORT"],
            Feature::SupportInterface => ["Support interface", "SUPPORT-INTERFACE"],
            Feature::PrimeTower => ["Prime tower", "PRIME-TOWER"],
        };
        match self {
            Self::Orca => orca,
            Self::Cura => cura,
        }
    }
}

struct Writer {
    slicer: Slicer,
    line_width: f64,
    print: PrintText,
    nozzle: Point,
    /// Cura writes the sum of the filament pushed out, OrcaSlicer each move's own.
    extruded: f64,
    feature: Option<Feature>,
    tool: u8,
}

impl Writer {
    fn new(slicer: Slicer, line_width: f64) -> Self {
        Self {
            slicer,
            line_width,
            print: PrintText { text: String::new(), strokes: Vec::new(), layers: Vec::new() },
            nozzle: [0.0, 0.0],
            extruded: 0.0,
            feature: None,
            tool: 0,
        }
    }

    fn raw(&mut self, line: &str) {
        self.print.text.push_str(line);
        self.print.text.push('\n');
    }

    /// OrcaSlicer's header, the definitions of the `objects` (with outlines if `located`) and the start code.
    fn start_orca(&mut self, layer_count: u32, objects: &[PrintObject], located: bool, temperature: u32) {
        self.raw("; HEADER_BLOCK_START");
        self.raw("; generated by OrcaSlicer 1.0.0");
        self.raw(&format!("; total layer number: {layer_count}"));
        self.raw("; HEADER_BLOCK_END");
        for PrintObject { name, center: [x, y], polygon } in objects {
            let outline = if located {
                let points: Vec<String> = polygon.iter().map(|[x, y]| format!("[{x},{y}]")).collect();
                format!(" CENTER={x},{y} POLYGON=[{}]", points.join(","))
            } else {
                String::new()
            };
            self.raw(&format!("EXCLUDE_OBJECT_DEFINE NAME={name}{outline}"));
        }
        for line in ["M190 S60", &format!("M109 S{temperature}"), ";TYPE:Custom", "G28", "G90", "M83"] {
            self.raw(line);
        }
        self.raw(&format!("SET_PRINT_STATS_INFO TOTAL_LAYER={layer_count}"));
    }

    fn start_cura(&mut self, layer_count: u32) {
        let header = [";FLAVOR:Marlin", ";Generated with Cura_SteamEngine 1.0.0", "M190 S60", "M109 S210"];
        // The priming line is start code: it stands before the first `;LAYER:`.
        let start = ["G28", "G90", "M82", "G92 E0", "G1 Z0.3 F720", "G1 X10 Y10 F7200", "G1 X10 Y200 E12 F1500"];
        for line in header.into_iter().chain(start).chain(["G92 E0"]) {
            self.raw(line);
        }
        self.raw(&format!(";LAYER_COUNT:{layer_count}"));
    }

    /// Ends the layer before and begins `number` (from 1).
    fn layer(&mut self, number: u32) {
        self.end_layer();
        let height = f64::from(number) * LAYER_HEIGHT;
        match self.slicer {
            Slicer::Orca => {
                self.raw(";LAYER_CHANGE");
                self.raw(&format!(";Z:{height:.3}"));
                self.raw(&format!(";HEIGHT:{LAYER_HEIGHT}"));
                self.raw(&format!("SET_PRINT_STATS_INFO CURRENT_LAYER={number}"));
                self.raw(&format!("G1 Z{height:.3} F720"));
            }
            Slicer::Cura => {
                self.raw(&format!(";LAYER:{}", number - 1));
                self.raw(&format!("G0 F720 Z{height:.3}"));
            }
        }
        self.feature = None;
        let first = self.print.strokes.len();
        self.print.layers.push(first..first);
    }

    fn end_layer(&mut self) {
        let strokes = self.print.strokes.len();
        if let Some(layer) = self.print.layers.last_mut() {
            layer.end = strokes;
            self.retract(-RETRACTION);
        }
    }

    fn retract(&mut self, amount: f64) {
        match self.slicer {
            Slicer::Orca => self.raw(&format!("G1 E{amount:.5} F2100")),
            Slicer::Cura => {
                self.extruded += amount;
                self.raw(&format!("G1 F2100 E{:.5}", self.extruded));
            }
        }
    }

    fn feature(&mut self, feature: Feature) {
        if self.feature != Some(feature) {
            self.feature = Some(feature);
            self.raw(&format!(";TYPE:{}", self.slicer.type_name(feature)));
        }
    }

    fn travel(&mut self, to: Point) {
        let command = match self.slicer {
            Slicer::Orca => "G1",
            Slicer::Cura => "G0",
        };
        self.raw(&format!("{command} X{:.3} Y{:.3} F12000", to[0], to[1]));
        self.nozzle = to;
    }

    fn extrude(&mut self, to: Point) {
        let from = self.nozzle;
        let length = (to[0] - from[0]).hypot(to[1] - from[1]);
        let amount = length * self.line_width * LAYER_HEIGHT / FILAMENT_AREA;
        let value = match self.slicer {
            Slicer::Orca => amount,
            Slicer::Cura => {
                self.extruded += amount;
                self.extruded
            }
        };
        // Writing to a `String` cannot fail.
        let _ = writeln!(self.print.text, "G1 X{:.3} Y{:.3} E{value:.5}", to[0], to[1]);
        self.nozzle = to;
        let end = u32::try_from(self.print.text.len()).unwrap_or(u32::MAX);
        let stroke = Stroke { end, from: from.map(|value| value as f32), to: to.map(|value| value as f32) };
        self.print.strokes.push(stroke);
    }

    /// The closed outline.
    fn wall(&mut self, outline: &[Point]) {
        let Some(&first) = outline.first() else { return };
        self.travel(first);
        for &point in outline.iter().skip(1).chain([&first]) {
            self.extrude(point);
        }
    }

    fn hatch(&mut self, outline: &[Point], spacing: f64, angle: f64) {
        for [from, to] in hatching(outline, spacing, angle) {
            self.travel(from);
            self.extrude(to);
        }
    }

    /// Two walls and the infill inside them, solid for bottoms and tops.
    fn body(&mut self, outline: &[Point], layer: u32, is_solid: bool) {
        self.feature(Feature::InnerWall);
        self.wall(&inset(outline, self.line_width));
        self.feature(Feature::OuterWall);
        self.wall(outline);
        let (feature, spacing) =
            if is_solid { (Feature::SolidInfill, self.line_width) } else { (Feature::SparseInfill, SPARSE_SPACING) };
        self.feature(feature);
        let angle = if layer.is_multiple_of(2) { FRAC_PI_4 } else { 3.0 * FRAC_PI_4 };
        self.hatch(&inset(outline, 2.0 * self.line_width), spacing, angle);
    }

    /// The moves of one object between the commands of `exclude_object`.
    fn object(&mut self, name: &str, print: impl FnOnce(&mut Self)) {
        self.raw(&format!("EXCLUDE_OBJECT_START NAME={name}"));
        print(self);
        self.raw(&format!("EXCLUDE_OBJECT_END NAME={name}"));
    }

    /// Happy Hare rewrites `T<n>` in the file to this command; the tool is primed on the tower.
    fn change_tool(&mut self, tool: u8) {
        if tool == self.tool {
            return;
        }
        self.tool = tool;
        self.retract(-RETRACTION);
        self.raw(&format!("MMU_CHANGE_TOOL TOOL={tool}"));
        self.feature(Feature::PrimeTower);
        let tower = rectangle([40.0, 230.0], [55.0, 245.0]);
        self.wall(&tower);
        self.retract(RETRACTION);
        self.hatch(&inset(&tower, self.line_width), 1.5, 0.0);
    }

    fn finish(mut self) -> PrintText {
        self.end_layer();
        self.print
    }
}

/// The objects of `exclude_object` as a print: two boats with skirt and support, a cube and a spacer.
fn boats(layer_count: u32) -> PrintText {
    let mut writer = Writer::new(Slicer::Orca, LINE_WIDTH);
    writer.start_orca(layer_count, &PRINT_OBJECTS, true, 210);
    for layer in 1..=layer_count {
        writer.layer(layer);
        if layer <= 2 {
            writer.feature(Feature::Skirt);
            for margin in [0.0, LINE_WIDTH] {
                writer.wall(&rectangle([64.0 - margin, 64.0 - margin], [238.0 + margin, 181.0 + margin]));
            }
        }
        for object in &PRINT_OBJECTS {
            match object.name {
                "CALIBRATION_CUBE" | "SPACER_M3" => small_part(&mut writer, object, layer, layer_count),
                _ => writer.object(object.name, |writer| boat(writer, object, layer)),
            }
        }
    }
    writer.finish()
}

/// Flared hull up to layer 75, a cabin with a supported roof overhang up to 180, then a chimney.
fn boat(writer: &mut Writer, object: &PrintObject, layer: u32) {
    let [x, y] = object.center;
    match layer {
        ..=75 => {
            let flare = 0.82 + 0.18 * (f64::from(layer) / 50.0).min(1.0);
            writer.body(&scaled(object.polygon, object.center, flare), layer, layer <= 3 || layer > 72);
        }
        76..=165 => {
            writer.body(&rectangle([x - 20.0, y - 10.0], [x + 2.0, y + 10.0]), layer, false);
            let (feature, spacing) =
                if layer > 163 { (Feature::SupportInterface, LINE_WIDTH) } else { (Feature::Support, SUPPORT_SPACING) };
            writer.feature(feature);
            writer.hatch(&rectangle([x + 4.0, y - 8.0], [x + 11.0, y + 8.0]), spacing, FRAC_PI_2);
        }
        166..=180 => {
            let roof = rectangle([x - 22.0, y - 12.0], [x + 12.0, y + 12.0]);
            writer.body(&roof, layer, layer <= 169 || layer > 177);
        }
        _ => {
            let chimney = circle([x - 10.0, y], 4.0);
            writer.feature(Feature::InnerWall);
            writer.wall(&inset(&chimney, LINE_WIDTH));
            writer.feature(Feature::OuterWall);
            writer.wall(&chimney);
        }
    }
}

/// The 20 mm cube and the 3 mm high spacer beside the large parts.
fn small_part(writer: &mut Writer, object: &PrintObject, layer: u32, layer_count: u32) {
    let is_cube = object.name == "CALIBRATION_CUBE";
    let height = if is_cube { CUBE_LAYERS } else { 15 }.min(layer_count);
    if layer <= height {
        writer.object(object.name, |writer| {
            writer.body(object.polygon, layer, layer <= 3 || layer + 3 > height);
        });
    }
}

/// The same objects as two-colour vases, named without outlines: the tools swap objects every 100 layers.
fn long_job() -> PrintText {
    let mut writer = Writer::new(Slicer::Orca, WIDE_LINE_WIDTH);
    writer.start_orca(LONG_JOB_LAYERS, &PRINT_OBJECTS, false, 310);
    for layer in 1..=LONG_JOB_LAYERS {
        writer.layer(layer);
        let band = (layer - 1) / 100;
        let mut parts: Vec<(u8, &PrintObject)> = PRINT_OBJECTS
            .iter()
            .enumerate()
            .filter(|(_, object)| match object.name {
                "CALIBRATION_CUBE" => layer <= CUBE_LAYERS,
                "SPACER_M3" => layer <= 15,
                _ => true,
            })
            .map(|(index, object)| (((index as u32 + band) % 2) as u8, object))
            .collect();
        // The mounted tool first: one change per layer.
        let mounted = writer.tool;
        parts.sort_by_key(|(tool, _)| *tool != mounted);
        for (tool, object) in parts {
            writer.change_tool(tool);
            match object.name {
                "CALIBRATION_CUBE" | "SPACER_M3" => small_part(&mut writer, object, layer, LONG_JOB_LAYERS),
                _ => writer.object(object.name, |writer| vase(writer, object, layer)),
            }
        }
    }
    writer.finish()
}

/// The hull's outline, narrower and wider again every 50 mm of height.
fn vase(writer: &mut Writer, object: &PrintObject, layer: u32) {
    let waist = 0.78 + 0.2 * (TAU * f64::from(layer) * LAYER_HEIGHT / 50.0).cos();
    let outline = scaled(object.polygon, object.center, waist);
    writer.body(&outline, layer, layer <= 3 || layer > LONG_JOB_LAYERS - 3);
}

/// Cura's form of the cube alone, without `exclude_object`.
fn cube() -> PrintText {
    let mut writer = Writer::new(Slicer::Cura, LINE_WIDTH);
    writer.start_cura(CUBE_LAYERS);
    let outlines = PRINT_OBJECTS.iter().filter(|object| object.name == "CALIBRATION_CUBE");
    for object in outlines {
        for layer in 1..=CUBE_LAYERS {
            writer.layer(layer);
            if layer == 1 {
                writer.feature(Feature::Skirt);
                writer.wall(&scaled(object.polygon, object.center, 1.4));
            }
            writer.raw(";MESH:calibration_cube.stl");
            writer.body(object.polygon, layer, layer <= 4 || layer > CUBE_LAYERS - 4);
        }
    }
    writer.finish()
}

fn rectangle([left, front]: Point, [right, back]: Point) -> Vec<Point> {
    vec![[left, front], [right, front], [right, back], [left, back]]
}

fn circle([x, y]: Point, radius: f64) -> Vec<Point> {
    (0..16).map(|corner| f64::from(corner) / 16.0 * TAU).map(|a| [x + radius * a.cos(), y + radius * a.sin()]).collect()
}

fn scaled(outline: &[Point], [x, y]: Point, factor: f64) -> Vec<Point> {
    outline.iter().map(|point| [x + (point[0] - x) * factor, y + (point[1] - y) * factor]).collect()
}

/// The outline with the width and depth of its bounding box smaller by `by` on every side.
fn inset(outline: &[Point], by: f64) -> Vec<Point> {
    let bounds = |axis: usize| {
        let values = outline.iter().map(|point| point[axis]);
        values.fold([f64::MAX, f64::MIN], |[low, high], value| [low.min(value), high.max(value)])
    };
    let sides = [bounds(0), bounds(1)];
    let shrink = |point: &Point| {
        [0, 1].map(|axis| {
            let [low, high] = sides[axis];
            let middle = (low + high) / 2.0;
            middle + (point[axis] - middle) * (1.0 - 2.0 * by / (high - low)).max(0.0)
        })
    };
    outline.iter().map(shrink).collect()
}

/// Lines `spacing` apart across a convex outline at `angle`, back and forth.
fn hatching(outline: &[Point], spacing: f64, angle: f64) -> Vec<[Point; 2]> {
    let (sin, cos) = angle.sin_cos();
    let turned: Vec<Point> = outline.iter().map(|[x, y]| [x * cos + y * sin, y * cos - x * sin]).collect();
    let back = |[x, y]: Point| [x * cos - y * sin, y * cos + x * sin];
    let low = turned.iter().map(|point| point[1]).fold(f64::MAX, f64::min);
    let high = turned.iter().map(|point| point[1]).fold(f64::MIN, f64::max);
    let mut lines = Vec::new();
    let mut at = low + spacing / 2.0;
    while at < high {
        let edges = turned.iter().zip(turned.iter().cycle().skip(1));
        let mut crossings: Vec<f64> = edges
            .filter(|(from, to)| (from[1] <= at) != (to[1] <= at))
            .map(|(from, to)| from[0] + (at - from[1]) / (to[1] - from[1]) * (to[0] - from[0]))
            .collect();
        crossings.sort_by(f64::total_cmp);
        if let [first, .., last] = crossings[..] {
            let [first, last] = if lines.len() % 2 == 0 { [first, last] } else { [last, first] };
            lines.push([back([first, at]), back([last, at])]);
        }
        at += spacing;
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::Catalog;
    use crate::print_objects::Definitions;

    const FILES: [&str; 4] = ["benchy.gcode", "long_job.gcode", "calibration_cube.gcode", "unread.gcode"];

    #[test]
    fn every_layer_of_a_demo_file_has_moves_and_the_file_stays_small() {
        for name in FILES {
            let print = of(name);
            let layer_count = Catalog::demo().find(name).unwrap().layer_count;

            assert_eq!(print.layers.len(), layer_count as usize, "{name}");
            assert!(print.layers.iter().all(|layer| !layer.is_empty()), "{name}");
            assert!(print.text.len() < 5_000_000, "{name}: {} bytes", print.text.len());
        }
    }

    #[test]
    fn the_moves_stay_on_the_bed() {
        for name in FILES {
            let on_bed = |point: [f32; 2]| point.iter().all(|value| (0.0..=300.0).contains(value));

            assert!(of(name).strokes.iter().all(|stroke| on_bed(stroke.from) && on_bed(stroke.to)), "{name}");
        }
    }

    #[test]
    fn the_objects_are_defined_as_exclude_object_reports_them() {
        for name in FILES {
            let file = Catalog::demo().find(name).unwrap().clone();
            let text = &of(name).text;
            let defined: Vec<&str> = text.lines().filter(|line| line.starts_with("EXCLUDE_OBJECT_DEFINE")).collect();
            let outlined = defined.iter().filter(|line| line.contains("POLYGON=[[")).count();

            let (all, located) = match file.object_definitions() {
                Definitions::None => (0, 0),
                Definitions::NamesOnly => (PRINT_OBJECTS.len(), 0),
                Definitions::Located => (PRINT_OBJECTS.len(), PRINT_OBJECTS.len()),
            };
            assert_eq!((defined.len(), outlined), (all, located), "{name}");
        }
    }

    #[test]
    fn hatching_stays_inside_the_outline_and_turns_at_each_line() {
        let lines = hatching(&rectangle([0.0, 0.0], [10.0, 3.0]), 1.0, 0.0);

        assert_eq!(lines, [[[0.0, 0.5], [10.0, 0.5]], [[10.0, 1.5], [0.0, 1.5]], [[0.0, 2.5], [10.0, 2.5]]]);
    }
}
