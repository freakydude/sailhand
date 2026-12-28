//! Blocks of the file in, layers out. Holds the text not yet read, the lines of the layer being read, at most
//! [`MAX_HELD_LINES`] lines kept back at the start and a bounded number of objects and colour changes.

use std::collections::{HashMap, VecDeque};

use super::command::Command;
use super::motion::{Motion, Path};
use super::{
    ColourChange, Dialect, Layer, LayerTooLarge, Line, LineKind, MAX_LAYER_LINES, Mark, NO_OBJECT, ReadOptions,
    is_within_reach,
};

/// A longer line is skipped, so that a file without line breaks does not fill the memory. The outline of an object, the
/// longest command, takes a few kB.
const MAX_COMMAND_BYTES: usize = 256 * 1024;

/// In mm. Wider is no line but a blob: filament pushed out again after a retraction on a very short move.
const MAX_LINE_WIDTH: f32 = 3.0;

/// In mm, without metadata.
const DEFAULT_LAYER_HEIGHT: f64 = 0.1;

/// In mm. Heights in the file have three decimals; their differences are not exact.
const HEIGHT_TOLERANCE: f64 = 1e-4;

/// Lines of a known slicer before its first type or layer comment are kept back, at most this many.
const MAX_HELD_LINES: usize = 10_000;

/// Names and outlines, far more than fit on a bed. Lines of further objects belong to none.
const MAX_OBJECTS: usize = 10_000;

/// Of all outlines together; an outline has some ten to a hundred.
const MAX_OUTLINE_POINTS: usize = 200_000;

/// Real files have a few.
const MAX_COLOUR_CHANGES: usize = 1_000;

pub struct GcodeReader {
    text: Text,
    interpreter: Interpreter,
    failed: bool,
}

impl GcodeReader {
    pub fn new(options: ReadOptions) -> Self {
        Self { text: Text::default(), interpreter: Interpreter::new(options), failed: false }
    }

    /// The next bytes of the file, cut anywhere. Take all layers out before the next block.
    pub fn push(&mut self, block: &[u8]) {
        self.text.push(block);
    }

    /// The end of the file: a last line without a line break counts too.
    pub fn finish(&mut self) {
        self.text.ended = true;
    }

    /// `None` means more bytes, or the end after [`finish`](Self::finish).
    pub fn next_layer(&mut self) -> Result<Option<Layer>, LayerTooLarge> {
        if self.failed {
            return Err(LayerTooLarge);
        }
        loop {
            if let Some(layer) = self.interpreter.layers.next_done() {
                return Ok(Some(layer));
            }
            let Some((line, end)) = self.text.next_line() else { break };
            if let Err(error) = self.interpreter.read(line, end) {
                self.failed = true;
                self.interpreter.layers.lines = Vec::new();
                return Err(error);
            }
        }
        if self.text.ended {
            self.interpreter.layers.end();
        }
        Ok(self.interpreter.layers.next_done())
    }

    /// Offset after the last line used up.
    pub fn read_until(&self) -> u32 {
        self.text.offset
    }

    /// The outlines of the objects on the bed, in mm, as far as the slicer defined them.
    pub fn outlines(&self) -> &[Vec<[f32; 2]>] {
        &self.interpreter.outlines
    }

    /// In upper case, as Klipper reports it.
    pub fn object_name(&self, object: u16) -> Option<&str> {
        self.interpreter.objects.get(usize::from(object)).map(String::as_str)
    }

    pub fn colour_changes(&self) -> &[ColourChange] {
        &self.interpreter.colour_changes
    }
}

/// The part of the file that is loaded and not yet read.
#[derive(Default)]
struct Text {
    bytes: Vec<u8>,
    /// Start of the first line not read.
    start: usize,
    /// Up to here there is no line break.
    searched: usize,
    /// Of `start`, in the file.
    offset: u32,
    ended: bool,
    skips_line: bool,
}

impl Text {
    fn push(&mut self, block: &[u8]) {
        self.bytes.drain(..self.start);
        self.searched -= self.start;
        self.start = 0;
        self.bytes.extend_from_slice(block);
    }

    /// The next line and the offset after it. Klipper counts the bytes with the line break (`virtual_sdcard.py`,
    /// `work_handler`).
    fn next_line(&mut self) -> Option<(&[u8], u32)> {
        let line_break = self.bytes[self.searched..].iter().position(|byte| *byte == b'\n');
        let (end, next) = match line_break {
            Some(distance) => (self.searched + distance, self.searched + distance + 1),
            None if self.ended && self.start < self.bytes.len() => (self.bytes.len(), self.bytes.len()),
            None => {
                self.searched = self.bytes.len();
                if self.searched - self.start > MAX_COMMAND_BYTES {
                    self.skips_line = true;
                    self.use_up(self.searched);
                }
                return None;
            }
        };
        let start = self.start;
        self.use_up(next);
        let is_too_long = std::mem::take(&mut self.skips_line) || end - start > MAX_COMMAND_BYTES;
        Some((if is_too_long { &[] } else { &self.bytes[start..end] }, self.offset))
    }

    fn use_up(&mut self, until: usize) {
        self.offset = self.offset.saturating_add(u32::try_from(until - self.start).unwrap_or(u32::MAX));
        self.start = until;
        self.searched = until;
    }
}

/// Carries out line by line and keeps what holds for the lines to come.
struct Interpreter {
    dialect: Dialect,
    motion: Motion,
    tool: u8,
    object: u16,
    /// Of the lines to come, as the slicer's comments say; `None` is not drawn.
    kind: Option<LineKind>,
    /// The lines to come lie under the part.
    in_raft: bool,
    /// Names in the order of their first mention, at most [`MAX_OBJECTS`]; [`Line::object`] is the index.
    objects: Vec<String>,
    /// The index of each name.
    object_indices: HashMap<String, u16>,
    outlines: Vec<Vec<[f32; 2]>>,
    /// At most [`MAX_COLOUR_CHANGES`].
    colour_changes: Vec<ColourChange>,
    layers: LayerBuilder,
}

impl Interpreter {
    fn new(options: ReadOptions) -> Self {
        Self {
            dialect: options.dialect,
            motion: Motion::new(),
            tool: 0,
            object: NO_OBJECT,
            kind: Some(LineKind::Part),
            in_raft: false,
            objects: Vec::new(),
            object_indices: HashMap::new(),
            outlines: Vec::new(),
            colour_changes: Vec::new(),
            layers: LayerBuilder::new(options),
        }
    }

    fn read(&mut self, line: &[u8], end: u32) -> Result<(), LayerTooLarge> {
        let line = line.trim_ascii();
        if let Some(comment) = line.strip_prefix(b";") {
            self.read_comment(comment, end);
            return Ok(());
        }
        let Some(command) = Command::split(line) else { return Ok(()) };
        match self.motion.follow(&command) {
            Some(path) if path.draws() && !self.dialect.is_travel(&command) => self.draw(&path, end),
            Some(_) => Ok(()),
            None => {
                self.read_tool(&command);
                self.read_object(&command);
                Ok(())
            }
        }
    }

    fn read_comment(&mut self, comment: &[u8], end: u32) {
        let comment = std::str::from_utf8(comment).ok();
        let Some(mark) = comment.and_then(|comment| self.dialect.read_comment(comment)) else { return };
        match mark {
            Mark::LayerStart { raft } => {
                self.layers.drop_held();
                self.layers.begin_marked();
                self.in_raft = raft;
            }
            Mark::Lines(kind) => {
                self.layers.drop_held();
                self.kind = kind;
            }
            Mark::Height(height) => self.layers.marked_height = Some(f64::from(height)),
            Mark::Tool(tool) => self.tool = tool,
            Mark::Colour { tool, color } => {
                if self.colour_changes.len() < MAX_COLOUR_CHANGES {
                    self.colour_changes.push(ColourChange { offset: end, tool, color });
                }
            }
        }
    }

    fn draw(&mut self, path: &Path, end: u32) -> Result<(), LayerTooLarge> {
        // Cura's raft carries the types of the support; it is shown like a brim.
        let Some(kind) = self.kind.map(|kind| if self.in_raft { LineKind::Rim } else { kind }) else { return Ok(()) };
        self.layers.enter(path);
        let filament = path.extrusion_per_segment();
        let mut from = path.start();
        for to in path.points() {
            self.layers.add(Line {
                from: [from[0] as f32, from[1] as f32],
                to: [to[0] as f32, to[1] as f32],
                z: to[2] as f32,
                width: self.layers.width(filament, distance(from, to)),
                end,
                object: self.object,
                tool: self.tool,
                kind,
            })?;
            from = to;
        }
        Ok(())
    }

    /// `T<n>`; `MMU_CHANGE_TOOL`, into which Happy Hare rewrites it (`components/mmu_server.py`, `process_file`), and
    /// `MMU_CHANGE_TOOL_STANDALONE`; `ACTIVATE_EXTRUDER` (`klippy/kinematics/extruder.py`).
    fn read_tool(&mut self, command: &Command) {
        if let (b'T', number) = command.letter_and_number() {
            self.tool = tool_number(number).unwrap_or(self.tool);
        } else if command.is("MMU_CHANGE_TOOL") || command.is("MMU_CHANGE_TOOL_STANDALONE") {
            let parameters = command.parameters();
            let tool = parameters.as_ref().and_then(|parameters| parameters.get("TOOL"));
            self.tool = tool.and_then(|tool| tool_number(tool.as_bytes())).unwrap_or(self.tool);
        } else if command.is("ACTIVATE_EXTRUDER") {
            let parameters = command.parameters();
            let extruder = parameters.as_ref().and_then(|parameters| parameters.get("EXTRUDER"));
            // Klipper does nothing if the extruder is active already.
            if let Some(tool) = extruder.and_then(tool_of_extruder).filter(|tool| *tool != self.tool) {
                self.tool = tool;
                self.motion.change_extruder();
            }
        }
    }

    /// `klippy/extras/exclude_object.py`
    fn read_object(&mut self, command: &Command) {
        if command.is("EXCLUDE_OBJECT_END") {
            self.object = NO_OBJECT;
        } else if command.is("EXCLUDE_OBJECT_START") {
            let parameters = command.parameters();
            if let Some(name) = parameters.as_ref().and_then(|parameters| parameters.get("NAME")) {
                self.object = self.object_index(name.to_uppercase());
            }
        } else if command.is("EXCLUDE_OBJECT_DEFINE")
            && let Some(parameters) = command.parameters()
        {
            if parameters.get("RESET").is_some_and(|reset| !reset.is_empty()) {
                self.object = NO_OBJECT;
                self.outlines.clear();
            } else if let Some(polygon) = parameters.get("POLYGON") {
                self.read_outline(polygon);
            }
        }
    }

    fn read_outline(&mut self, polygon: &str) {
        if self.outlines.len() == MAX_OBJECTS {
            return;
        }
        let Ok(outline) = serde_json::from_str::<Vec<[f32; 2]>>(polygon) else { return };
        let known_points: usize = self.outlines.iter().map(Vec::len).sum();
        let fits = known_points + outline.len() <= MAX_OUTLINE_POINTS;
        let is_real = !outline.is_empty() && outline.iter().flatten().all(|side| is_within_reach(f64::from(*side)));
        if fits && is_real {
            self.outlines.push(outline);
        }
    }

    fn object_index(&mut self, name: String) -> u16 {
        if let Some(index) = self.object_indices.get(&name) {
            return *index;
        }
        if self.objects.len() == MAX_OBJECTS {
            return NO_OBJECT;
        }
        let index = u16::try_from(self.objects.len()).unwrap_or(NO_OBJECT);
        self.object_indices.insert(name.clone(), index);
        self.objects.push(name);
        index
    }
}

fn tool_number(digits: &[u8]) -> Option<u8> {
    std::str::from_utf8(digits).ok()?.parse().ok()
}

/// `add_printer_objects`: the sections are `extruder`, `extruder1`, `extruder2`, …
fn tool_of_extruder(name: &str) -> Option<u8> {
    match name.strip_prefix("extruder")? {
        "" => Some(0),
        number => tool_number(number.as_bytes()).filter(|tool| *tool > 0),
    }
}

fn distance(from: [f64; 3], to: [f64; 3]) -> f64 {
    from.iter().zip(to).map(|(from, to)| (to - from) * (to - from)).sum::<f64>().sqrt()
}

/// Collects the lines of a layer and tells where the next one begins: at the slicer's marks, without them by height.
struct LayerBuilder {
    /// Of the filament, in mm².
    filament_area: f64,
    /// From the metadata, in mm.
    sliced_height: Option<f64>,
    /// The same, or a default.
    layer_height: f64,
    /// How high the lines of the current layer are by the rise, in mm.
    line_height: f64,
    /// As the slicer says; it counts before the rise.
    marked_height: Option<f64>,
    /// The lowest layer so far: where one begins no higher, it lies on the bed.
    lowest: Option<f64>,
    /// Height at which the current layer began.
    start: Option<f64>,
    /// The slicer marked a layer start, so only its marks begin layers.
    follows_marks: bool,
    /// The next line is the first of a marked layer.
    awaits_first_line: bool,
    /// Number of the last layer closed.
    closed: u32,
    lines: Vec<Line>,
    /// Closed layers not yet given out.
    done: VecDeque<Layer>,
    /// Lines so far that may be start code and keep `done` back; `None` once that is settled.
    held: Option<usize>,
}

impl LayerBuilder {
    fn new(options: ReadOptions) -> Self {
        let sliced_height = options.layer_height.map(f64::from).filter(|height| *height > 0.0);
        let layer_height = sliced_height.unwrap_or(DEFAULT_LAYER_HEIGHT);
        Self {
            filament_area: std::f64::consts::PI * (f64::from(options.filament_diameter) / 2.0).powi(2),
            sliced_height,
            layer_height,
            line_height: layer_height,
            marked_height: None,
            lowest: None,
            start: None,
            follows_marks: false,
            awaits_first_line: false,
            closed: 0,
            lines: Vec::new(),
            done: VecDeque::new(),
            held: (options.dialect != Dialect::Generic).then_some(0),
        }
    }

    /// Begins a new layer if the path leaves the current one, or is the first after a mark. A whole arc belongs to
    /// one layer.
    fn enter(&mut self, path: &Path) {
        let height = path.height();
        let leaves = |start: f64| (height - start).abs() > self.layer_height / 2.0 - HEIGHT_TOLERANCE;
        let begins = if self.follows_marks { self.awaits_first_line } else { self.start.is_none_or(leaves) };
        if !begins {
            return;
        }
        // In a spiral the step to the next layer says nothing about the height of its lines. Neither does a step down, as
        // from Cura's first layer on a raft; there the slicer's setting counts.
        if !path.climbs() {
            self.line_height = self.rise_to(height).or(self.sliced_height).unwrap_or(self.line_height);
        }
        self.lowest = Some(self.lowest.map_or(height, |lowest| lowest.min(height)));
        self.start = Some(height);
        self.awaits_first_line = false;
        self.close();
    }

    fn begin_marked(&mut self) {
        self.close();
        self.follows_marks = true;
        self.awaits_first_line = true;
    }

    /// The first type or layer comment shows that the lines held back are start code.
    fn drop_held(&mut self) {
        if self.held.take().is_some() {
            self.done.clear();
            self.lines.clear();
            self.closed = 0;
            self.lowest = None;
            self.start = None;
            self.line_height = self.layer_height;
        }
    }

    /// The end of the file: without a type or layer comment the lines held back count.
    fn end(&mut self) {
        self.held = None;
        self.close();
    }

    fn next_done(&mut self) -> Option<Layer> {
        if self.held.is_some() { None } else { self.done.pop_front() }
    }

    /// From the layer below; from the bed for the first layer, also that of the next object when they are printed one
    /// after the other.
    fn rise_to(&self, height: f64) -> Option<f64> {
        let starts_on_bed = self.lowest.is_none_or(|lowest| height < lowest + HEIGHT_TOLERANCE);
        let below = if starts_on_bed { 0.0 } else { self.start.unwrap_or(0.0) };
        Some(height - below).filter(|rise| *rise > 0.0)
    }

    fn width(&self, filament: f64, length: f64) -> f32 {
        let height = self.marked_height.unwrap_or(self.line_height);
        ((filament * self.filament_area / (length * height)) as f32).min(MAX_LINE_WIDTH)
    }

    fn add(&mut self, line: Line) -> Result<(), LayerTooLarge> {
        if self.lines.len() == MAX_LAYER_LINES {
            return Err(LayerTooLarge);
        }
        self.lines.push(line);
        self.held = self.held.map(|held| held + 1).filter(|held| *held < MAX_HELD_LINES);
        Ok(())
    }

    /// Without a line there is no layer.
    fn close(&mut self) {
        if !self.lines.is_empty() {
            self.closed += 1;
            self.done.push_back(Layer { number: self.closed, lines: std::mem::take(&mut self.lines) });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{ColourChange, Dialect, Line, LineKind, MAX_LAYER_LINES, NO_OBJECT};
    use super::*;

    const OPTIONS: ReadOptions =
        ReadOptions { dialect: Dialect::Generic, filament_diameter: 1.75, layer_height: Some(0.2) };

    fn reader_of(text: impl AsRef<[u8]>) -> GcodeReader {
        let mut reader = GcodeReader::new(OPTIONS);
        reader.push(text.as_ref());
        reader.finish();
        reader
    }

    fn rest_of(reader: &mut GcodeReader) -> Vec<Layer> {
        std::iter::from_fn(|| reader.next_layer().unwrap()).collect()
    }

    fn layers_of(text: impl AsRef<[u8]>) -> Vec<Layer> {
        rest_of(&mut reader_of(text))
    }

    /// The lines of one command after a start at 0/0 on a layer of 0.2 mm.
    fn lines_of(command: &str) -> Vec<Line> {
        layers_of(format!("G1 Z0.2\n{command}\n")).into_iter().flat_map(|layer| layer.lines).collect()
    }

    fn line_of(command: &str) -> Line {
        lines_of(command)[0]
    }

    fn tool_after(command: &str) -> u8 {
        line_of(&format!("{command}\nG1 X10 E1")).tool
    }

    fn object_of(command: &str) -> String {
        let mut reader = reader_of(format!("{command}\nG1 X10 Z0.2 E1\n"));
        let object = rest_of(&mut reader)[0].lines[0].object;
        reader.object_name(object).unwrap().to_owned()
    }

    /// Layers at the given heights, one line each.
    fn stack(heights: impl IntoIterator<Item = f64>) -> String {
        let square = |(index, z): (usize, f64)| format!("G1 X{} Y0 Z{z}\nG1 Y10 E{}\n", index % 7, index + 1);
        heights.into_iter().enumerate().map(square).collect()
    }

    /// A reader of the slicer's file without metadata of the layer height.
    fn read_as(dialect: Dialect, text: &str) -> (Vec<Layer>, GcodeReader) {
        let mut reader = GcodeReader::new(ReadOptions { dialect, ..OPTIONS });
        reader.push(text.as_bytes());
        reader.finish();
        (rest_of(&mut reader), reader)
    }

    /// Kind and tool of every line, per layer.
    fn kinds_and_tools(layers: &[Layer]) -> Vec<Vec<(LineKind, u8)>> {
        layers.iter().map(|layer| layer.lines.iter().map(|line| (line.kind, line.tool)).collect()).collect()
    }

    fn assert_widths(layers: &[Layer], expected: f32) {
        let widths: Vec<_> = layers.iter().flat_map(|layer| &layer.lines).map(|line| line.width).collect();
        assert!(!widths.is_empty());
        assert!(widths.iter().all(|width| (width - expected).abs() < 0.002), "{widths:?}");
    }

    use LineKind::{Part, Rim, Support};

    /// After PrusaSlicer's `GCode.cpp` (`_do_export`, `change_layer`, `_extrude`, `emit_custom_gcode_per_print_z`)
    /// and `WipeTower.cpp`. 0.45 mm wide lines of 10 mm.
    const PRUSA_FILE: &str = "; generated by PrusaSlicer 2.9.0 on 2026-12-01 at 10:00:00 UTC
M83 ; use relative distances for extrusion
;TYPE:Custom
G28
G1 Z0.4 F600
G1 X60 E9 ; intro line
;LAYER_CHANGE
;Z:0.2
;HEIGHT:0.2
G1 Z.2 F7800
;TYPE:Skirt/Brim
;WIDTH:0.45
G1 X0 Y0
G1 X10 E.3742
;TYPE:External perimeter
G1 Y10 E.3742
;TYPE:Support material
G1 X0 E.3742
;HEIGHT:0.2
;TYPE:Wipe tower
G1 Y0 E.3742
T1
;TYPE:Support material interface
G1 X10 E.3742
;LAYER_CHANGE
;Z:0.4
;HEIGHT:0.2
G1 Z.4
G1 Y10 E.3742
;COLOR_CHANGE,T1,#FF8000
;TYPE:Perimeter
G1 X0 E.3742
G1 E-2 F2100 ; end code
M104 S0
";

    #[test]
    fn a_prusa_slicer_file() {
        let (layers, reader) = read_as(Dialect::Prusa, PRUSA_FILE);
        assert_eq!(
            kinds_and_tools(&layers),
            [vec![(Rim, 0), (Part, 0), (Support, 0), (Support, 1)], vec![(Support, 1), (Part, 1)]]
        );
        assert_eq!(layers.iter().map(|layer| layer.number).collect::<Vec<_>>(), [1, 2]);
        assert_widths(&layers, 0.45);
        let change = PRUSA_FILE.find(";TYPE:Perimeter").unwrap() as u32;
        assert_eq!(reader.colour_changes(), [ColourChange { offset: change, tool: 1, color: [0xff, 0x80, 0, 0xff] }]);
    }

    /// After SuperSlicer's `GCode.cpp` and `GCodeWriter.cpp` (`toolchange` for Klipper).
    #[test]
    fn a_super_slicer_file() {
        let text = "; generated by SuperSlicer 2.5.59 on 2026-12-01 at 10:00:00
M83
;TYPE:Custom
G1 X60 Z0.4 E9
;LAYER_CHANGE
;Z:0.2
;HEIGHT:0.2
G1 Z.2
G1 X0
;TYPE:Skirt
G1 X10 E.3742
;TYPE:External perimeter
G1 Y10 E.3742
;TYPE:Wipe tower
G1 X0 E.3742
ACTIVATE_EXTRUDER EXTRUDER=extruder1 ; change extruder
G92 E0
;TYPE:Support material
G1 Y0 E.3742
;LAYER_CHANGE
;Z:0.4
;HEIGHT:0.2
G1 Z.4
;TYPE:Solid infill
G1 X10 E.3742
";
        let (layers, _) = read_as(Dialect::SuperSlicer, text);
        assert_eq!(kinds_and_tools(&layers), [vec![(Rim, 0), (Part, 0), (Support, 1)], vec![(Part, 1)]]);
        assert_widths(&layers, 0.45);
    }

    /// After OrcaSlicer's `GCode.cpp`, `GCodeWriter.cpp` (`toolchange_prefix`) and `WipeTower2.cpp`.
    #[test]
    fn an_orca_slicer_file() {
        let text = "; HEADER_BLOCK_START
; generated by OrcaSlicer 2.3.0 on 2026-12-01 at 10:00:00
; HEADER_BLOCK_END
M83
;TYPE:Custom
G1 X60 Z0.4 E9
;LAYER_CHANGE
;Z:0.2
;HEIGHT:0.2
G1 Z.2
G1 X0
;TYPE:Brim
G1 X10 E.3742
;TYPE:Skirt
G1 Y10 E.3742
;TYPE:Outer wall
G1 X0 E.3742
;TYPE:Prime tower
T1
G1 Y0 E.3742
;TYPE:Support
G1 X10 E.3742
; MANUAL_TOOL_CHANGE T2
;TYPE:Support transition
G1 Y10 E.3742
;LAYER_CHANGE
;Z:0.4
;HEIGHT:0.2
G1 Z.4
;TYPE:Support interface
G1 X0 E.3742
T0
;TYPE:Top surface
G1 Y0 E.3742
;TYPE:Custom
G1 X10 E.3742
";
        let (layers, _) = read_as(Dialect::Orca, text);
        assert_eq!(
            kinds_and_tools(&layers),
            [vec![(Rim, 0), (Rim, 0), (Part, 0), (Support, 1), (Support, 2)], vec![(Support, 2), (Part, 0)]]
        );
        assert_widths(&layers, 0.45);
    }

    /// After preFlight's `GCode.cpp` (`change_layer`, `_extrude`) and `WipeTower.cpp`, two extruders.
    #[test]
    fn a_preflight_file() {
        let text = "; generated by preFlight 1.5.0 on 2026-12-28 at 21:24:12 UTC
;TYPE:Custom
M83 ; use relative distances for extrusion
G1 X60 Z0.4 E9
;LAYER_CHANGE:1
;Z:0.2
;HEIGHT:0.2
G1 Z.2
G1 X0
;TYPE:Skirt/Brim
;WIDTH:0.45
G1 X10 E.3742
;TYPE:Interlocking perimeter
;Interlocking: E100% F100.0%
G1 Y10 E.3742
;HEIGHT:0.2
;TYPE:Wipe tower
G1 X0 E.3742
T1
G1 X10 E.3742
;TYPE:Support material
G1 Y0 E.3742
;TYPE:Support interface
G1 X0 E.3742
;BEFORE_LAYER_CHANGE
;0.4
;LAYER_CHANGE:2
;Z:0.4
;HEIGHT:0.2
G1 Z.4
;TYPE:Serpentine
G1 Y10 E.3742
";
        let (layers, _) = read_as(Dialect::PreFlight, text);
        assert_eq!(kinds_and_tools(&layers), [vec![(Rim, 0), (Part, 0), (Support, 1), (Support, 1)], vec![(Part, 1)]]);
        assert_widths(&layers, 0.45);
    }

    /// One extruder for several materials: `GCodeWriter::toolchange` in `master_27` writes `T<n>` for Klipper too.
    #[test]
    fn a_super_slicer_file_for_one_extruder_with_several_materials() {
        let text = "M83
;LAYER_CHANGE
;HEIGHT:0.2
G1 Z.2
;TYPE:Perimeter
G1 X10 E.3742
;TYPE:Wipe tower
T1 ; change filament
G92 E0
G1 Y10 E.3742
;TYPE:Perimeter
G1 X0 E.3742
";
        let (layers, _) = read_as(Dialect::SuperSlicer, text);
        assert_eq!(kinds_and_tools(&layers), [vec![(Part, 0), (Part, 1)]]);
    }

    /// `raft_airgap` and `layer_0_z_overlap`: the first layer of the part lies higher than the second. Heights of a file
    /// of Cura 5.14.1 with layers of 0.1 mm.
    #[test]
    fn a_cura_layer_below_the_one_before_keeps_its_width() {
        let text = "M83
;LAYER:-1
G0 X0 Y0 Z1
;TYPE:SUPPORT
G1 X10 E1.8711
;LAYER:0
G0 Z1.2
;TYPE:WALL-OUTER
G1 Y10 E0.3742
;LAYER:1
G0 Z1.15
;TYPE:WALL-OUTER
G1 X0 E0.1871
;LAYER:2
G0 Z1.25
;TYPE:WALL-OUTER
G1 Y0 E0.1871
";
        let mut reader = GcodeReader::new(ReadOptions { dialect: Dialect::Cura, layer_height: Some(0.1), ..OPTIONS });
        reader.push(text.as_bytes());
        reader.finish();
        let layers = rest_of(&mut reader);
        assert_eq!(layers.iter().map(|layer| layer.lines[0].z).collect::<Vec<_>>(), [1.0, 1.2, 1.15, 1.25]);
        assert_widths(&layers, 0.45);
    }

    /// `magic_spiralize`: the first layer after the bottom begins with a flat wall (`FffGcodeWriter.cpp`, where
    /// `initial_bottom_layers` is reached), which gives the height of the spiral. Here from 0.3 mm to 0.2 mm.
    #[test]
    fn a_cura_vase_takes_its_height_from_the_flat_wall_before_the_spiral() {
        let text = "M83
;LAYER:0
G0 X0 Y0 Z0.3
;TYPE:SKIN
G1 X10 E0.5613
;LAYER:1
G0 Z0.5
;TYPE:WALL-OUTER
G1 Y10 E0.3742
G1 X0 Z0.6 E0.3742
G1 Y0 Z0.7 E0.3742
;LAYER:2
;TYPE:WALL-OUTER
G1 X10 Z0.8 E0.3742
G1 Y10 Z0.9 E0.3742
";
        let (layers, _) = read_as(Dialect::Cura, text);
        assert_eq!(layers.iter().map(|layer| layer.lines.len()).collect::<Vec<_>>(), [1, 3, 2]);
        assert_widths(&layers, 0.45);
    }

    /// After preFlight's `SpiralVase.cpp`: the layer begins at the height of the last one and climbs, the last one ends
    /// with a flat pass that feeds less and less.
    #[test]
    fn a_preflight_vase_ends_with_a_flat_pass_in_the_same_layer() {
        let text = "M83
;LAYER_CHANGE:1
;HEIGHT:0.3
G1 Z.3
;TYPE:Solid infill
G1 X10 E.5613
;LAYER_CHANGE:2
;HEIGHT:0.2
G1 Z.3
;TYPE:External perimeter
G1 Y10 Z.4 E.3742
G1 X0 Z.5 E.3742
G1 Y0 E.1871
G1 X10 E0
";
        let (layers, _) = read_as(Dialect::PreFlight, text);
        assert_eq!(layers.iter().map(|layer| layer.lines.len()).collect::<Vec<_>>(), [1, 3]);
        assert_eq!(layers[1].lines[2].z, 0.5);
    }

    /// `complete_objects` and Cura's `one_at_a_time`: the slicer counts the layers of each object from the start again.
    #[test]
    fn objects_one_after_the_other_start_on_the_bed_again() {
        let object = |layer: fn(u32) -> String| {
            format!("{}G1 Z0.3\nG1 X10 E0.5613\n{}G1 Z0.5\nG1 X0 E0.3742\n", layer(0), layer(1))
        };
        let preflight = object(|index| {
            let height = if index == 0 { 0.3 } else { 0.2 };
            format!(";LAYER_CHANGE:{}\n;HEIGHT:{height}\n;TYPE:Perimeter\n", index + 1)
        });
        let cura = object(|index| format!(";LAYER:{index}\n;TYPE:WALL-OUTER\n"));
        for (dialect, object) in [(Dialect::PreFlight, preflight), (Dialect::Cura, cura)] {
            let (layers, _) = read_as(dialect, &format!("M83\n{object}G1 Z10\n{object}"));
            assert_eq!(layers.iter().map(|layer| layer.number).collect::<Vec<_>>(), [1, 2, 3, 4], "{dialect:?}");
            assert_eq!(layers.iter().map(|layer| layer.lines[0].z).collect::<Vec<_>>(), [0.3, 0.5, 0.3, 0.5]);
            assert_widths(&layers, 0.45);
        }
    }

    /// `prime_during_travel_ratio`: the way to the next line pushes the filament back out.
    #[test]
    fn a_cura_travel_that_primes_is_no_line() {
        let text = "M83
;LAYER:0
G0 Z0.2
;TYPE:WALL-OUTER
G1 X10 E0.3742
G1 E-0.8
G0 X50 Y50 E0.8
G1 X60 E0.3742
";
        let (layers, _) = read_as(Dialect::Cura, text);
        assert_eq!(layers[0].lines.iter().map(|line| line.to).collect::<Vec<_>>(), [[10.0, 0.0], [60.0, 50.0]]);
        // Klipper itself makes no difference between `G0` and `G1`, and another slicer may extrude with either.
        assert_eq!(read_as(Dialect::Generic, text).0[0].lines.len(), 3);
    }

    /// After CuraEngine's `gcode/GCodeExport.cpp` and `LayerPlan::writeGCode`; no `;HEIGHT:`, absolute extrusion.
    const CURA_FILE: &str = ";FLAVOR:Marlin
;Generated with Cura_SteamEngine 5.9.0
M82 ;absolute extrusion mode
G28
G92 E0
G1 Z0.1
G1 X60 E9 ; intro line
G92 E0
;LAYER_COUNT:3
;LAYER:0
G0 F6000 X0 Y0 Z0.3
;TYPE:SKIRT
G1 F1800 X10 E0.5613
;MESH:cube.stl
;TYPE:WALL-OUTER
G1 Y10 E1.1226
;TYPE:PRIME-TOWER
G1 X0 E1.6839
;MESH:NONMESH
T1
G92 E0
;TYPE:SUPPORT
G1 Y0 E0.5613
;LAYER:1
G0 Z0.5
;TYPE:SUPPORT-INTERFACE
G1 X10 E0.9355
;TYPE:FILL
G1 Y10 E1.3097
";

    #[test]
    fn a_cura_file_takes_its_heights_from_the_rise() {
        let (layers, _) = read_as(Dialect::Cura, CURA_FILE);
        assert_eq!(kinds_and_tools(&layers), [vec![(Rim, 0), (Part, 0), (Support, 1)], vec![(Support, 1), (Part, 1)]]);
        assert_eq!(layers.iter().map(|layer| layer.number).collect::<Vec<_>>(), [1, 2]);
        // E gives 0.45 mm at 0.3 mm for the first layer and at 0.2 mm for the second.
        assert_widths(&layers, 0.45);
    }

    #[test]
    fn a_cura_raft_lies_under_the_part_like_a_brim() {
        let text = "M83
;LAYER:-2
G0 X0 Y0 Z0.3
;TYPE:SUPPORT
G1 X10 E0.5613
;TYPE:PRIME-TOWER
G1 Y10 E0.5613
;LAYER:-1
G0 Z0.5
;TYPE:SUPPORT-INTERFACE
G1 X0 E0.3742
;LAYER:0
G0 Z0.7
;TYPE:WALL-OUTER
G1 Y0 E0.3742
";
        let (layers, _) = read_as(Dialect::Cura, text);
        assert_eq!(kinds_and_tools(&layers), [vec![(Rim, 0)], vec![(Rim, 0)], vec![(Part, 0)]]);
        assert_widths(&layers, 0.45);
    }

    /// E for 0.45 mm at 0.2, 0.08 and 0.2 mm.
    #[test]
    fn adaptive_layers_have_their_widths() {
        let prusa = "M83
;LAYER_CHANGE
;HEIGHT:0.2
G1 Z0.2
;TYPE:Perimeter
G1 X10 E0.3742
;LAYER_CHANGE
;HEIGHT:0.08
G1 Z0.28
G1 Y10 E0.1497
;LAYER_CHANGE
;HEIGHT:0.2
G1 Z0.48
G1 X0 E0.3742
";
        let cura = "M83
;LAYER:0
G0 Z0.2
;TYPE:WALL-OUTER
G1 X10 E0.3742
;LAYER:1
G0 Z0.28
;TYPE:WALL-OUTER
G1 Y10 E0.1497
;LAYER:2
G0 Z0.48
;TYPE:WALL-OUTER
G1 X0 E0.3742
";
        for (dialect, text) in [(Dialect::Prusa, prusa), (Dialect::Cura, cura)] {
            let (layers, _) = read_as(dialect, text);
            assert_eq!(layers.len(), 3, "{dialect:?}");
            assert_widths(&layers, 0.45);
        }
    }

    /// `;HEIGHT:` of support within a layer and a layer of support alone, both closer to the part than half a layer.
    #[test]
    fn support_at_its_own_height_leaves_the_part_as_it_is() {
        let text = "M83
;LAYER_CHANGE
;HEIGHT:0.2
G1 Z0.2
;TYPE:Perimeter
G1 X10 E0.3742
;LAYER_CHANGE
;HEIGHT:0.15
G1 Z0.35
;TYPE:Support material
G1 Y10 E0.2807
;LAYER_CHANGE
;HEIGHT:0.2
G1 Z0.4
;HEIGHT:0.15
G1 X0 E0.2807
;HEIGHT:0.2
;TYPE:Perimeter
G1 Y0 E0.3742
";
        let (layers, _) = read_as(Dialect::Prusa, text);
        assert_eq!(layers.iter().map(|layer| layer.lines.len()).collect::<Vec<_>>(), [1, 1, 2]);
        assert_widths(&layers, 0.45);
    }

    #[test]
    fn after_a_layer_mark_only_marks_begin_layers() {
        let text = "M83\n;LAYER:0\nG0 Z0.2\nG1 X10 E1\nG1 Y10 Z0.4 E1\nG1 X0 Z0.6 E1\n;LAYER:1\nG1 Y0 E1\n";
        let (layers, _) = read_as(Dialect::Cura, text);
        assert_eq!(layers.iter().map(|layer| layer.lines.len()).collect::<Vec<_>>(), [3, 1]);
    }

    #[test]
    fn a_layer_is_given_at_the_mark_of_the_next() {
        let text = "M83\n;LAYER:0\nG1 X10 Z0.2 E1\n;LAYER:1\nG1 X0 Z0.4 E1\n";
        let mut reader = GcodeReader::new(ReadOptions { dialect: Dialect::Cura, ..OPTIONS });
        reader.push(text.as_bytes());
        assert_eq!(reader.next_layer().unwrap().unwrap().number, 1);
        assert_eq!(reader.read_until() as usize, text.find("G1 X0").unwrap());
        assert_eq!(reader.next_layer(), Ok(None));
    }

    #[test]
    fn start_code_before_the_first_type_or_layer_comment_is_not_drawn() {
        for comment in [";LAYER:0", ";TYPE:WALL-OUTER"] {
            // Two heights, so that the start code alone already ends a layer.
            let text = format!("M83\nG1 Z0.1\nG1 X60 E9\nG1 Z2\nG1 X0 E9\n{comment}\nG1 Z0.2\nG1 X10 E0.3742\n");
            let (layers, reader) = read_as(Dialect::Cura, &text);
            assert_eq!(layers.len(), 1, "{comment}");
            assert_eq!((layers[0].number, layers[0].lines.len()), (1, 1), "{comment}");
            assert_widths(&layers, 0.45);
            assert_eq!(reader.read_until() as usize, text.len());
        }
    }

    #[test]
    fn a_file_without_type_or_layer_comments_is_drawn_completely() {
        let text = stack([0.2, 0.4, 0.6]);
        for dialect in [Dialect::Prusa, Dialect::SuperSlicer, Dialect::Orca, Dialect::PreFlight, Dialect::Cura] {
            assert_eq!(read_as(dialect, &text).0, layers_of(&text), "{dialect:?}");
        }
    }

    #[test]
    fn lines_are_held_back_up_to_a_bound() {
        // Back and forth, so that every command is a line.
        let lines = |indices: std::ops::Range<usize>| {
            indices.map(|index| format!("G1 X{} E1\n", index % 2)).collect::<String>()
        };
        let mut reader = GcodeReader::new(ReadOptions { dialect: Dialect::Prusa, ..OPTIONS });
        // Two layers: the first is complete and still held.
        let last = MAX_HELD_LINES - 1;
        reader.push(format!("M83\nG1 X9 Z0.2\n{}G1 Z0.4\n{}", lines(0..5), lines(5..last)).as_bytes());
        assert_eq!(reader.next_layer(), Ok(None));
        reader.push(lines(last..MAX_HELD_LINES).as_bytes());
        assert_eq!(reader.next_layer().unwrap().unwrap().lines.len(), 5);
        assert_eq!(reader.next_layer(), Ok(None));
        // Too late to be start code.
        reader.push(b";TYPE:Perimeter\nG1 X5 E1\n");
        reader.finish();
        let rest = rest_of(&mut reader);
        assert_eq!(rest.iter().map(|layer| layer.lines.len()).collect::<Vec<_>>(), [MAX_HELD_LINES - 4]);
        assert_eq!(rest[0].number, 2);
    }

    #[test]
    fn the_size_of_the_blocks_does_not_matter_for_a_slicer() {
        let whole = read_as(Dialect::Cura, CURA_FILE).0;
        for size in [1, 7, 64] {
            let mut reader = GcodeReader::new(ReadOptions { dialect: Dialect::Cura, ..OPTIONS });
            let mut layers = Vec::new();
            for block in CURA_FILE.as_bytes().chunks(size) {
                reader.push(block);
                layers.extend(rest_of(&mut reader));
            }
            reader.finish();
            layers.extend(rest_of(&mut reader));
            assert!(layers == whole, "blocks of {size}");
        }
    }

    #[test]
    fn a_line_stays_small() {
        assert!(size_of::<Line>() <= 32);
    }

    #[test]
    fn the_width_follows_from_the_extruded_volume() {
        // 0.45 wide, 0.2 high, 1.75 mm: E = 0.45 * 0.2 * 10 / 2.405
        let line = line_of("G1 X10 Y0 E0.3742");
        assert!((line.width - 0.45).abs() < 0.002, "{}", line.width);
        assert_eq!((line.from, line.to, line.z), ([0.0, 0.0], [10.0, 0.0], 0.2));
        assert_eq!((line.object, line.tool, line.kind), (NO_OBJECT, 0, LineKind::Part));
    }

    #[test]
    fn the_height_of_a_line_is_the_rise_from_the_layer_below() {
        let widths: Vec<_> = layers_of(stack([0.3, 0.5, 0.65])).iter().map(|layer| layer.lines[0].width).collect();
        assert_eq!(widths.len(), 3);
        for (width, height) in widths.iter().zip([0.3, 0.2, 0.15]) {
            assert!((width - 0.2405 / height).abs() < 0.001, "{width} for {height}");
        }
    }

    #[test]
    fn the_next_object_starts_on_the_bed_again() {
        let layers = layers_of(stack([0.3, 0.5, 0.7, 0.3, 0.5]));
        assert_eq!(layers.len(), 5);
        assert_eq!(layers[3].lines[0].width, layers[0].lines[0].width);
        assert!((layers[4].lines[0].width - layers[1].lines[0].width).abs() < 0.001);
    }

    #[test]
    fn a_purge_line_above_the_first_layer_does_not_change_its_height() {
        let widths: Vec<_> = layers_of(stack([0.8, 0.2, 0.4])).iter().map(|layer| layer.lines[0].width).collect();
        assert_eq!(widths.len(), 3);
        assert!(widths[1..].iter().all(|width| (width - 0.2405 / 0.2).abs() < 0.001), "{widths:?}");
    }

    #[test]
    fn a_blob_does_not_become_a_wide_line() {
        assert_eq!(line_of("G1 X0.01 E5").width, MAX_LINE_WIDTH);
    }

    #[test]
    fn only_moves_in_the_plane_that_extrude_are_lines() {
        assert!(lines_of("G1 X10 E-0.4").is_empty());
        assert!(lines_of("G1 X10").is_empty());
        assert!(lines_of("G1 E5").is_empty());
        assert!(lines_of("G1 Z5 E5").is_empty());
        assert_eq!(lines_of("G0 X10 E1").len(), 1);
    }

    #[test]
    fn lines_are_split_as_klipper_does() {
        assert_eq!(lines_of("N12 g1x10y0e1").len(), 1);
        assert_eq!(lines_of("  G1 X10 E1 ; wall").len(), 1);
        assert!(lines_of("; G1 X10 E1").is_empty());
        assert!(lines_of("MY_MACRO X=10 E=1").is_empty());
    }

    #[test]
    fn an_arc_becomes_several_lines_of_the_same_command() {
        let lines = lines_of("G1 X10\nG3 X0 Y10 I-10 E3");
        assert_eq!(lines.len(), 15);
        assert!(lines.array_windows().all(|[line, next]| line.to == next.from && line.end == next.end));
        assert_eq!(lines[14].to, [0.0, 10.0]);
        assert!(lines.iter().all(|line| (line.width - lines[0].width).abs() < 0.001));
    }

    #[test]
    fn modes_origin_and_saved_states_reach_the_lines() {
        assert_eq!(line_of("M83\nG92 X100\nG1 X110 E1").to, [10.0, 0.0]);
        let saved = "SAVE_GCODE_STATE NAME=a\nG1 X5\nG91\nRESTORE_GCODE_STATE NAME=a MOVE=1\nG1 X10 E1";
        assert_eq!((line_of(saved).from, line_of(saved).to), ([0.0, 0.0], [10.0, 0.0]));
    }

    #[test]
    fn objects_have_upper_case_names_and_end() {
        assert_eq!(object_of("EXCLUDE_OBJECT_START NAME='my part'"), "MY PART");
        assert_eq!(object_of("exclude_object_start name=käse"), "KÄSE");

        let mut reader = reader_of(
            "EXCLUDE_OBJECT_DEFINE NAME=b\nEXCLUDE_OBJECT_START NAME=a\nG1 X1 Z0.2 E1\nEXCLUDE_OBJECT_END NAME=a\n\
             G1 X2 E2\nEXCLUDE_OBJECT_START NAME=b\nG1 X3 E3\nEXCLUDE_OBJECT_END\nEXCLUDE_OBJECT_START NAME=A\nG1 X4 E4",
        );
        let objects: Vec<_> = rest_of(&mut reader)[0].lines.iter().map(|line| line.object).collect();
        let names: Vec<_> = objects.iter().map(|object| reader.object_name(*object)).collect();
        assert_eq!(names, [Some("A"), None, Some("B"), Some("A")]);
        assert_eq!(objects[1], NO_OBJECT);
    }

    #[test]
    fn outlines_come_from_the_definitions() {
        let mut reader = reader_of(
            "EXCLUDE_OBJECT_DEFINE NAME=a CENTER=5,5 POLYGON=[[0,0],[10.5,0],[10,-10]]\n\
             EXCLUDE_OBJECT_DEFINE NAME=b\nEXCLUDE_OBJECT_DEFINE NAME=c POLYGON=[[broken\n\
             EXCLUDE_OBJECT_DEFINE NAME=d POLYGON=[]\n",
        );
        rest_of(&mut reader);
        assert_eq!(reader.outlines(), [vec![[0.0, 0.0], [10.5, 0.0], [10.0, -10.0]]]);
    }

    #[test]
    fn a_file_names_only_so_many_objects() {
        let start = |index: usize| format!("EXCLUDE_OBJECT_START NAME=part{index}\nG1 X{} Z0.2 E1\n", index % 2 + 1);
        let text = "M83\n".to_owned() + &(0..MAX_OBJECTS + 5).chain([3]).map(start).collect::<String>();
        let mut reader = reader_of(text);
        let objects: Vec<_> = rest_of(&mut reader)[0].lines.iter().map(|line| line.object).collect();

        let last = MAX_OBJECTS - 1;
        assert_eq!(reader.object_name(objects[last]), Some(format!("PART{last}").as_str()));
        assert_eq!(objects[MAX_OBJECTS..], [NO_OBJECT, NO_OBJECT, NO_OBJECT, NO_OBJECT, NO_OBJECT, 3]);
        assert_eq!(reader.interpreter.objects.len(), MAX_OBJECTS);
    }

    #[test]
    fn a_file_has_only_so_many_outlines_and_points() {
        let define = |points: usize| {
            let points = vec!["[1,1]"; points].join(",");
            format!("EXCLUDE_OBJECT_DEFINE NAME=a POLYGON=[{points}]\n")
        };
        let mut reader = reader_of(define(1).repeat(MAX_OBJECTS + 5));
        rest_of(&mut reader);
        assert_eq!(reader.outlines().len(), MAX_OBJECTS);

        const POINTS: usize = 30_000;
        let many = define(POINTS).repeat(MAX_OUTLINE_POINTS / POINTS + 2);
        let mut reader = reader_of(many.clone() + &define(1));
        rest_of(&mut reader);
        let points = |reader: &GcodeReader| reader.outlines().iter().map(Vec::len).sum::<usize>();
        assert_eq!(points(&reader), MAX_OUTLINE_POINTS / POINTS * POINTS + 1);

        let mut reader = reader_of(many + "EXCLUDE_OBJECT_DEFINE RESET=1\n" + &define(POINTS));
        rest_of(&mut reader);
        assert_eq!(points(&reader), POINTS, "after a reset there is room again");
    }

    #[test]
    fn a_file_plans_only_so_many_colour_changes() {
        let text = ";COLOR_CHANGE,T0,#FF8000\n".repeat(MAX_COLOUR_CHANGES + 5);
        let (_, reader) = read_as(Dialect::Prusa, &text);
        assert_eq!(reader.colour_changes().len(), MAX_COLOUR_CHANGES);
    }

    #[test]
    fn moves_beyond_every_printer_are_no_lines() {
        let far = "9".repeat(40);
        assert_eq!(lines_of("G1 X9999 E1\nG1 X0 E2").len(), 2);
        assert!(lines_of("G1 X10001 E1").is_empty());
        assert!(lines_of(&format!("G1 X{far} E1\nG1 X-{far} E2\nG1 X5 E3")).is_empty(), "nor the way back");
        assert!(lines_of(&format!("G92 Y{far}\nG1 X5 E3")).len() == 1);
        assert!(lines_of(&format!("G92 Y{far}\nG1 X5 Y0 E3")).is_empty());

        let text = format!("G1 X10 Z0.2 E1\nG1 X20 Z{far} E2\nG1 Z0.4\nG1 X30 E3\n");
        let layers = layers_of(&text);
        assert_eq!(layers.iter().map(|layer| layer.lines.len()).collect::<Vec<_>>(), [1, 1]);
        assert_eq!(layers[1].lines[0].width, layers_of("G1 X10 Z0.2 E1\nG1 Z0.4\nG1 X20 E2")[1].lines[0].width);
    }

    #[test]
    fn an_arc_that_leaves_every_printer_on_its_way_is_no_line() {
        assert!(lines_of("G2 X0 Y0 I6000 E9999").is_empty(), "a full circle that reaches 12 m");
        // Almost straight, as arc fitting writes it: only the centre is far off.
        assert!(!lines_of("G2 X10 Y0 I5 J-20000 E1").is_empty());
    }

    #[test]
    fn an_outline_beyond_every_printer_is_none() {
        let mut reader = reader_of(
            "EXCLUDE_OBJECT_DEFINE NAME=a POLYGON=[[0,0],[1e39,0],[0,1]]\n\
             EXCLUDE_OBJECT_DEFINE NAME=b POLYGON=[[0,0],[1,0],[0,1]]\n",
        );
        rest_of(&mut reader);
        assert_eq!(reader.outlines(), [vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]]]);
    }

    #[test]
    fn a_reset_forgets_the_outlines_but_not_the_names_of_lines_already_given() {
        let mut reader = reader_of(
            "EXCLUDE_OBJECT_DEFINE NAME=a POLYGON=[[0,0],[1,0],[1,1]]\nEXCLUDE_OBJECT_START NAME=a\nG1 X1 Z0.2 E1\n\
             EXCLUDE_OBJECT_DEFINE RESET=1\nG1 X2 E2\n",
        );
        let lines = rest_of(&mut reader).remove(0).lines;
        assert!(reader.outlines().is_empty());
        assert_eq!(reader.object_name(lines[0].object), Some("A"));
        assert_eq!(lines[1].object, NO_OBJECT);
    }

    #[test]
    fn every_way_to_change_the_tool_is_known() {
        assert_eq!(tool_after("T2"), 2);
        assert_eq!(tool_after("t2 ; blue"), 2);
        assert_eq!(tool_after("ACTIVATE_EXTRUDER EXTRUDER=extruder1"), 1);
        assert_eq!(tool_after("T1\nACTIVATE_EXTRUDER EXTRUDER=extruder"), 0);
        assert_eq!(tool_after("MMU_CHANGE_TOOL TOOL=3 SLICER_RETRACTION=0.8"), 3);
        assert_eq!(tool_after("MMU_CHANGE_TOOL TOOL=4 NEXT_POS=\"1.5,2\" ; T4"), 4);
        assert_eq!(tool_after("MMU_CHANGE_TOOL_STANDALONE RESTORE=0 TOOL=5"), 5);
    }

    #[test]
    fn an_unknown_tool_keeps_the_last_one() {
        for command in ["ACTIVATE_EXTRUDER EXTRUDER=belt", "T-1", "T", "T999", "MMU_CHANGE_TOOL GATE=3", "TOOL 3"] {
            assert_eq!(tool_after(&format!("T2\n{command}")), 2, "{command}");
        }
    }

    #[test]
    fn a_newly_activated_extruder_counts_from_zero() {
        let after = |extruder| lines_of(&format!("G1 X1 E50\nACTIVATE_EXTRUDER EXTRUDER={extruder}\nG1 X11 E0.3742"));
        assert_eq!(after("extruder1").len(), 2);
        assert_eq!(after("extruder").len(), 1, "it was active already");
    }

    #[test]
    fn a_z_hop_makes_no_layer() {
        let layers = layers_of("G1 Z0.2\nG1 X1 E1\nG1 Z1\nG1 X5\nG1 Z0.2\nG1 X6 E2\nG1 Z0.4\nG1 X7 E3");
        assert_eq!(layers.iter().map(|layer| layer.lines.len()).collect::<Vec<_>>(), [2, 1]);
    }

    #[test]
    fn layers_are_numbered_from_one() {
        let numbers: Vec<_> = layers_of(stack([0.2, 0.4, 0.6, 0.2])).iter().map(|layer| layer.number).collect();
        assert_eq!(numbers, [1, 2, 3, 4]);
    }

    #[test]
    fn half_a_layer_height_is_enough_for_a_layer() {
        assert_eq!(layers_of(stack([0.2, 0.3, 0.4, 0.5])).len(), 4);
        assert_eq!(layers_of(stack([0.2, 0.25, 0.29])).len(), 1);
    }

    #[test]
    fn without_metadata_a_layer_is_a_tenth_of_a_millimetre() {
        let count = |layer_height| {
            let mut reader = GcodeReader::new(ReadOptions { layer_height, ..OPTIONS });
            reader.push(stack([0.2, 0.25, 0.29]).as_bytes());
            reader.finish();
            rest_of(&mut reader).len()
        };
        assert_eq!([count(None), count(Some(0.0)), count(Some(0.2))], [2, 2, 1]);
    }

    /// One turn of 40 mm climbs 0.2 mm; E for a width of 0.45 mm.
    #[test]
    fn a_spiral_vase_makes_layers_and_keeps_its_width() {
        let mut text = "M83\nG1 Z0.2\nG1 X10 E0.3742\nG1 X0 E0.3742\n".to_owned();
        for step in 1..=400 {
            let [x, y] = [[10, 0], [10, 10], [0, 10], [0, 0]][(step - 1) % 4];
            text += &format!("G1 X{x} Y{y} Z{:.3} E0.3742\n", 0.2 + 0.05 * step as f64);
        }
        let layers = layers_of(text);
        assert_eq!(layers.len(), 201);
        for [below, above] in layers.array_windows() {
            assert!(above.lines[0].z - below.lines[0].z > 0.0999);
        }
        assert!(layers.iter().flat_map(|layer| &layer.lines).all(|line| (line.width - 0.45).abs() < 0.002));
    }

    #[test]
    fn a_layer_may_have_the_most_lines_and_not_one_more() {
        let zigzag = |count: usize| (0..count).map(|index| format!("G1 X{} E1\n", index % 2)).collect::<String>();
        let start = "M83\nG1 X9 Z0.2\n";
        assert_eq!(layers_of(start.to_owned() + &zigzag(MAX_LAYER_LINES))[0].lines.len(), MAX_LAYER_LINES);

        let mut reader = reader_of(start.to_owned() + &zigzag(MAX_LAYER_LINES + 1) + "G1 Z5\nG1 X5 E1\n");
        assert_eq!(reader.next_layer(), Err(LayerTooLarge));
        assert_eq!(reader.next_layer(), Err(LayerTooLarge));
    }

    #[test]
    fn offsets_count_bytes_as_klipper_does() {
        let first = "; Käse\r\n";
        let second = "G1 X10 Z0.2 E1\r\n";
        let third = "G1 X20 E2 ; ü\r\n";
        let mut reader = reader_of([first, second, third].concat());
        let ends: Vec<_> = rest_of(&mut reader)[0].lines.iter().map(|line| line.end as usize).collect();
        let after_second = first.len() + second.len();
        assert_eq!(ends, [after_second, after_second + third.len()]);
        assert_eq!(reader.read_until() as usize, after_second + third.len());
    }

    #[test]
    fn read_until_stops_after_the_line_that_ended_the_layer() {
        let text = stack([0.2, 0.4, 0.6]);
        let mut reader = reader_of(&text);
        let mut given = 0;
        while let Some(layer) = reader.next_layer().unwrap() {
            let used_up = &text.as_bytes()[..reader.read_until() as usize];
            assert!(used_up.ends_with(b"\n"));
            assert!(layer.lines.iter().all(|line| line.end > given && line.end <= reader.read_until()));
            given = layer.lines.last().unwrap().end;
        }
        assert_eq!(reader.read_until() as usize, text.len());
    }

    #[test]
    fn the_size_of_the_blocks_does_not_matter() {
        let text = format!(
            "; Käse\r\nEXCLUDE_OBJECT_DEFINE NAME=ä POLYGON=[[0,0],[9,0],[9,9]]\nEXCLUDE_OBJECT_START NAME=ä\n{}T1\n\
             G3 X20 Y20 I10 J10 E99\n;{}\nG92 E0\n{}G1 X50 E100",
            stack((1..200).map(|layer| f64::from(layer) * 0.2)),
            "x".repeat(MAX_COMMAND_BYTES + 5),
            stack([0.2, 0.4]),
        );
        let whole = layers_of(&text);
        assert!(whole.len() > 200);
        for size in [1, 7, 4096] {
            let mut reader = GcodeReader::new(OPTIONS);
            let mut layers = Vec::new();
            for block in text.as_bytes().chunks(size) {
                reader.push(block);
                layers.extend(rest_of(&mut reader));
            }
            reader.finish();
            layers.extend(rest_of(&mut reader));
            assert!(layers == whole, "blocks of {size}");
            assert_eq!(reader.read_until() as usize, text.len());
            assert_eq!(reader.object_name(0), Some("Ä"));
            assert_eq!(reader.outlines().len(), 1);
        }
    }

    #[test]
    fn text_used_up_is_dropped() {
        const BLOCK: usize = 4096;
        let mut reader = GcodeReader::new(OPTIONS);
        for block in stack((1..5000).map(|layer| f64::from(layer) * 0.2)).as_bytes().chunks(BLOCK) {
            reader.push(block);
            assert!(reader.text.bytes.len() < 2 * BLOCK);
            rest_of(&mut reader);
        }
        assert!(reader.text.bytes.capacity() <= 2 * BLOCK);
    }

    #[test]
    fn a_file_without_line_breaks_does_not_fill_the_memory() {
        let block = vec![b'x'; MAX_COMMAND_BYTES / 2];
        let mut reader = GcodeReader::new(OPTIONS);
        for _ in 0..20 {
            reader.push(&block);
            rest_of(&mut reader);
            assert!(reader.text.bytes.len() <= MAX_COMMAND_BYTES + block.len());
        }
        reader.push(b"\nG1 X10 Z0.2 E1");
        reader.finish();
        assert_eq!(rest_of(&mut reader).len(), 1);
    }

    #[test]
    fn broken_comments_are_skipped() {
        let mut text = b";TYPE:\xff\xfe\n".to_vec();
        text.extend_from_slice(b"G1 X10 Z0.2 E1 ;\xc3\n\xff\xfe\nG1 X20 E2\n");
        assert_eq!(layers_of(text)[0].lines.len(), 2);
    }

    #[test]
    fn a_letter_may_be_split_across_two_blocks() {
        let text = "EXCLUDE_OBJECT_START NAME=kä\nG1 X10 Z0.2 E1\n".as_bytes();
        let split = text.iter().position(|byte| !byte.is_ascii()).unwrap() + 1;
        let mut reader = GcodeReader::new(OPTIONS);
        reader.push(&text[..split]);
        assert_eq!(reader.next_layer(), Ok(None));
        reader.push(&text[split..]);
        reader.finish();
        assert_eq!(rest_of(&mut reader).len(), 1);
        assert_eq!(reader.object_name(0), Some("KÄ"));
    }

    #[test]
    fn an_empty_file_has_no_layer() {
        assert!(layers_of("").is_empty());
        assert!(layers_of("\n\n; nothing\n").is_empty());
    }

    #[test]
    fn a_file_cut_off_counts_up_to_its_end() {
        let mut reader = GcodeReader::new(OPTIONS);
        reader.push(b"G1 X10 Z0.2 E1\nG1 X20 E2");
        assert_eq!(reader.next_layer(), Ok(None));
        assert_eq!(reader.read_until(), 15);
        reader.finish();
        let layer = reader.next_layer().unwrap().unwrap();
        assert_eq!(layer.lines.iter().map(|line| line.end).collect::<Vec<_>>(), [15, 24]);
        assert_eq!(reader.next_layer(), Ok(None));
        assert_eq!(layers_of("G1 X10 Z0.2 E1\nG1 X20 E").remove(0).lines.len(), 1);
    }
}
