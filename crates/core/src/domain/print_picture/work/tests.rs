//! Drives [`PictureWork`] with files from memory, as the service does with files from Moonraker.

use super::super::sheet::Sheet;
use super::super::source::count;
use super::super::{Ink, Palette, Shade, UNKNOWN_FILAMENT, tool_colours};
use super::*;
use crate::color::Rgba;
use crate::domain::print_picture::PixelSize;
use crate::domain::spools::lanes;
use crate::sources::PrinterStatus;
use crate::sources::gcode_file::{Dialect, GcodeReader, Line, MAX_LAYER_LINES, ReadOptions};
use crate::sources::klipper::{BedPoint, Setup};
use crate::sources::moonraker_server::files::FileMetadata;
use crate::sources::spoolman::{SpoolmanState, test_spool};
use std::assert_matches;
use std::collections::HashMap;
use std::fmt::Write;

/// The place of the print page at 800x480.
pub(super) const SIZE: PixelSize = PixelSize { width: 272, height: 277 };
pub(super) const RED: Rgba = [0xED, 0x1E, 0x24, 0xFF];
pub(super) const BLUE: Rgba = [0x2E, 0xBD, 0xEF, 0xFF];
pub(super) const YELLOW: Rgba = [0xFF, 0xEB, 0x31, 0xFF];
/// Side of the towers in mm.
const SIDE: f32 = 30.0;

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Event {
    Facts(String),
    Recall(Recalled),
    /// With a drawing, or only the extent of the file.
    Keep(bool),
    Load(u64),
    Show(String),
    ShowNone,
}

pub(super) fn show(name: &str) -> Event {
    Event::Show(name.into())
}

pub(super) struct Host {
    pub(super) work: PictureWork,
    files: HashMap<String, (FileFacts, Vec<u8>)>,
    pub(super) picture: Option<PrintPicture>,
    pub(super) archive: HashMap<String, Keepsake>,
}

impl Host {
    pub(super) fn new() -> Self {
        let mut work = PictureWork::new();
        work.order(Some(order(None)));
        Self { work, files: HashMap::new(), picture: None, archive: HashMap::new() }
    }

    /// The same files and what was kept of them, after a restart of the program.
    pub(super) fn restarted(self) -> Self {
        let mut work = PictureWork::with_archive();
        work.order(Some(order(None)));
        Self { work, picture: None, ..self }
    }

    pub(super) fn with_archive(files: &[(&str, &str)]) -> Self {
        Self::with(files).restarted()
    }

    pub(super) fn with(files: &[(&str, &str)]) -> Self {
        let mut host = Self::new();
        for (name, text) in files {
            host.add(name, text, 1.0);
        }
        host
    }

    pub(super) fn add(&mut self, name: &str, text: &str, modified: f64) {
        self.files.insert(name.into(), (facts_of(name, text, modified), text.as_bytes().to_vec()));
    }

    /// One step with the answer to it; `None` when there is nothing to do.
    pub(super) fn step(&mut self) -> Option<Option<Event>> {
        Some(Some(match self.work.step() {
            Step::Idle => return None,
            Step::Worked | Step::Drawn { .. } => return Some(None),
            Step::Facts(name) => {
                self.work.facts(&name, self.files.get(&name).map(|(facts, _)| facts.clone()));
                Event::Facts(name)
            }
            Step::Recall(facts) => {
                let kept = self.archive.get(&facts.filename).map(|kept| kept.drawing.as_slice());
                Event::Recall(self.work.recalled(kept))
            }
            Step::Keep(keepsake) => {
                let event = Event::Keep(keepsake.portrait.is_some());
                self.archive.insert(keepsake.facts.filename.clone(), *keepsake);
                event
            }
            Step::Load(wanted) => {
                let (facts, bytes) = &self.files[&wanted.filename];
                assert_eq!(facts.modified, wanted.modified);
                let from = wanted.offset as usize;
                self.work.block(&wanted, Some(bytes[from..from + wanted.length as usize].to_vec()));
                Event::Load(wanted.offset)
            }
            Step::Show(picture) => {
                let event = picture.as_ref().map_or(Event::ShowNone, |picture| show(&picture.filename));
                self.picture = picture;
                event
            }
        }))
    }

    /// Everything that happens until there is nothing to do. No file here needs as many blocks as the bound.
    pub(super) fn run(&mut self) -> Vec<Event> {
        const MOST_LOADS: usize = 50;
        let mut events = Vec::new();
        while let Some(event) = self.step() {
            events.extend(event);
            let loads = events.iter().filter(|event| matches!(event, Event::Load(_))).count();
            assert!(loads <= MOST_LOADS, "the file is read again and again");
        }
        events
    }

    pub(super) fn shows(&mut self) -> Vec<Event> {
        self.run().into_iter().filter(|event| matches!(event, Event::Show(_) | Event::ShowNone)).collect()
    }

    pub(super) fn prepare(&mut self, name: &str) {
        self.work.order(Some(order(Some(name))));
    }

    pub(super) fn live(&self) -> &LivePass {
        match &self.work.pass {
            Some(Pass::Live(pass)) => pass,
            _ => panic!("no live picture is being drawn"),
        }
    }

    pub(super) fn live_ink(&self, point: [f32; 2], z: f32) -> Option<Ink> {
        ink_at(self.live().sheet(), point, z)
    }

    pub(super) fn whole_ink(&self, point: [f32; 2], z: f32) -> Option<Ink> {
        ink_at(self.work.whole.as_ref().unwrap().sheet(), point, z)
    }

    pub(super) fn live_colour(&self, point: [f32; 2], z: f32) -> [u8; 3] {
        let ink = self.live_ink(point, z).unwrap();
        let filaments = &self.work.run.as_ref().unwrap().course.filaments;
        filaments.shown().nth(usize::from(ink.filament)).unwrap()[0]
    }
}

fn ink_at(sheet: &Sheet, point: [f32; 2], z: f32) -> Option<Ink> {
    let [x, y] = sheet.place(point, z);
    sheet.canvas.row(y as u32).nth(x as usize).unwrap()
}

pub(super) fn order(prepared: Option<&str>) -> PictureOrder {
    PictureOrder {
        place: SIZE.into(),
        prepared: prepared.map(str::to_owned),
        tool_colours: vec![ToolColour::Loaded(RED)],
        bed: None,
        ahead: Vec::new(),
        is_ahead_resting: false,
    }
}

/// With a spool of these colours at each tool.
pub(super) fn coloured(prepared: Option<&str>, spools: &[Rgba]) -> PictureOrder {
    PictureOrder { tool_colours: spools.iter().copied().map(ToolColour::Loaded).collect(), ..order(prepared) }
}

fn dialect_of(text: &str) -> Dialect {
    if text.contains(";LAYER_CHANGE") {
        Dialect::Prusa
    } else if text.contains(";LAYER:") {
        Dialect::Cura
    } else {
        Dialect::Generic
    }
}

pub(super) fn facts_of(name: &str, text: &str, modified: f64) -> FileFacts {
    FileFacts {
        filename: name.into(),
        size: text.len() as u64,
        modified,
        dialect: dialect_of(text),
        height: layers_of(text).iter().flatten().map(|line| line.z).reduce(f32::max),
        layer_height: Some(0.2),
        filament_diameter: 1.75,
        filament_colors: vec![Some(BLUE)],
    }
}

fn layers_of(text: &str) -> Vec<Vec<Line>> {
    let options = ReadOptions { dialect: dialect_of(text), filament_diameter: 1.75, layer_height: Some(0.2) };
    let mut reader = GcodeReader::new(options);
    reader.push(text.as_bytes());
    reader.finish();
    std::iter::from_fn(|| reader.next_layer().unwrap_or(None)).map(|layer| layer.lines).collect()
}

fn moment(state: PrintState, name: &str, file_position: u64, nozzle: [f32; 2]) -> PrintMoment {
    PrintMoment { state, filename: name.into(), file_position, nozzle, excluded: Vec::new() }
}

/// Klipper has just finished this line; both count from 0.
pub(super) fn printing(name: &str, text: &str, layer: usize, line: usize) -> PrintMoment {
    let line = layers_of(text)[layer][line];
    moment(PrintState::Printing, name, line.end.into(), line.to)
}

fn heating(name: &str) -> PrintMoment {
    moment(PrintState::Printing, name, 0, [-100.0, -100.0])
}

pub(super) fn ended(state: PrintState, name: &str) -> PrintMoment {
    moment(state, name, 0, [-100.0, -100.0])
}

pub(super) fn excluding(moment: PrintMoment, objects: &[&str]) -> PrintMoment {
    PrintMoment { excluded: objects.iter().map(|object| (*object).to_owned()).collect(), ..moment }
}

/// Four walls of 0.4 mm, from the front left corner on against the clock.
fn square(text: &mut String, [x, y]: [f32; 2], side: f32) {
    writeln!(text, "G0 X{x} Y{y}").unwrap();
    for [x, y] in [[x + side, y], [x + side, y + side], [x, y + side], [x, y]] {
        writeln!(text, "G1 X{x} Y{y} E{}", side / 30.0).unwrap();
    }
}

fn outline(name: &str, [x, y]: [f32; 2], side: f32) -> String {
    let (right, back) = (x + side, y + side);
    format!("EXCLUDE_OBJECT_DEFINE NAME={name} POLYGON=[[{x},{y}],[{right},{y}],[{right},{back}],[{x},{back}]]\n")
}

pub(super) fn tower_without_outline(layers: usize) -> String {
    let mut text = String::from("M83\n");
    for layer in 1..=layers {
        writeln!(text, "G1 Z{:.2}", layer as f32 * 0.2).unwrap();
        square(&mut text, [0.0, 0.0], SIDE);
    }
    text
}

pub(super) fn tower(layers: usize) -> String {
    outline("TOWER", [0.0, 0.0], SIDE) + &tower_without_outline(layers)
}

/// Two towers layer by layer: `A` at the left, `B` 40 mm to the right.
pub(super) fn two_towers(layers: usize) -> String {
    let mut text = outline("A", [0.0, 0.0], SIDE) + &outline("B", [40.0, 0.0], SIDE) + "M83\n";
    for layer in 1..=layers {
        writeln!(text, "G1 Z{:.2}", layer as f32 * 0.2).unwrap();
        for (name, x) in [("A", 0.0), ("B", 40.0)] {
            writeln!(text, "EXCLUDE_OBJECT_START NAME={name}").unwrap();
            square(&mut text, [x, 0.0], SIDE);
            writeln!(text, "EXCLUDE_OBJECT_END NAME={name}").unwrap();
        }
    }
    text
}

/// The same towers one after the other.
fn towers_in_turn(layers: usize) -> String {
    let mut text = outline("A", [0.0, 0.0], SIDE) + &outline("B", [40.0, 0.0], SIDE) + "M83\n";
    for x in [0.0, 40.0] {
        for layer in 1..=layers {
            writeln!(text, "G1 Z{:.2}", layer as f32 * 0.2).unwrap();
            square(&mut text, [x, 0.0], SIDE);
        }
    }
    text
}

/// A file of more than `blocks` blocks of 1 MiB; the comments between the layers count for nothing. The type at the
/// start tells the reader that no start code follows.
fn long_tower(layers: usize, blocks: usize) -> String {
    let filler = format!("; {}\n", "x".repeat(1000)).repeat(blocks * 1050 / layers);
    let tower = format!(";TYPE:Outer wall\n{}", tower(layers));
    tower.split_inclusive("G1 Z").collect::<Vec<_>>().join(&format!("\n{filler}G1 Z")).replace("G1 Z\n", "\n")
}

/// As Cura writes it: a raft in layers of its own, `RAFT_MARGIN` wider than the part, and the part on top.
fn tower_on_raft(layers: usize) -> String {
    const RAFT_LAYERS: usize = 3;
    /// In mm; the default of `raft_margin` in `fdmprinter.def.json`.
    const RAFT_MARGIN: f32 = 15.0;
    let mut text = String::from("M83\n");
    for layer in 0..RAFT_LAYERS + layers {
        let number = layer as i32 - RAFT_LAYERS as i32;
        writeln!(text, ";LAYER:{number}\nG0 Z{:.2}", (layer + 1) as f32 * 0.2).unwrap();
        if layer < RAFT_LAYERS {
            text += ";TYPE:SUPPORT\n";
            square(&mut text, [-RAFT_MARGIN; 2], SIDE + 2.0 * RAFT_MARGIN);
        } else {
            text += ";TYPE:WALL-OUTER\n";
            square(&mut text, [0.0, 0.0], SIDE);
        }
    }
    text
}

fn assert_two_layers_at_most() {
    assert!((1..=2).contains(&count::most_alive()), "{} layers", count::most_alive());
}

#[test]
fn a_prepared_file_is_read_in_order_and_shown_once() {
    let text = long_tower(20, 2);
    let mut host = Host::with(&[("a", &text)]);
    host.prepare("a");
    let mib = 1 << 20;
    assert_eq!(
        host.run(),
        [Event::Facts("a".into()), Event::Load(0), Event::Load(mib), Event::Load(2 * mib), show("a")]
    );
    let image = &host.picture.as_ref().unwrap().image;
    assert_eq!((image.width, image.height, image.pixels.len()), (272, 277, 272 * 277 * 4));
    assert_eq!(host.run(), []);
    assert_two_layers_at_most();
}

#[test]
fn the_end_of_the_whole_part_tells_its_bytes_and_layers() {
    let text = tower(3);
    let mut host = Host::with(&[("a.gcode", &text)]);
    host.work.order(Some(order(Some("a.gcode"))));
    let drawn = loop {
        match host.work.step() {
            Step::Facts(name) => host.work.facts(&name, Some(facts_of(&name, &text, 1.0))),
            Step::Load(wanted) => {
                assert!(host.work.is_waiting_for_block());
                host.work.block(&wanted, Some(text.clone().into_bytes()));
                assert!(!host.work.is_waiting_for_block());
            }
            Step::Worked => {}
            other => break other,
        }
    };
    assert_eq!(drawn, Step::Drawn { bytes: text.len() as u64, layers: 3 });
}

#[test]
fn a_block_of_a_file_nobody_wants_any_more_is_not_waited_for() {
    let text = tower(3);
    let mut host = Host::with(&[("a.gcode", &text)]);
    host.work.order(Some(order(Some("a.gcode"))));
    host.work.step();
    host.work.facts("a.gcode", Some(facts_of("a.gcode", &text, 1.0)));
    assert_matches!(host.work.step(), Step::Load(_));

    host.work.order(Some(order(None)));
    host.work.step();

    assert!(!host.work.is_waiting_for_block());
}

#[test]
fn without_outlines_a_first_round_measures() {
    let mut host = Host::with(&[("a", &tower_without_outline(10)), ("b", &tower(10))]);
    host.prepare("a");
    assert_eq!(host.run(), [Event::Facts("a".into()), Event::Load(0), Event::Load(0), show("a")]);
    let measured = host.picture.clone().unwrap().image;

    host.prepare("b");
    assert_eq!(host.shows(), [Event::ShowNone, show("b")]);
    assert_eq!(host.picture.unwrap().image, measured, "the outline is the one of the lines");
}

#[test]
fn a_part_larger_than_its_outline_is_measured_and_drawn_again() {
    let small = outline("TOWER", [0.0, 0.0], 10.0) + &tower_without_outline(10);
    let mut host = Host::with(&[("a", &small), ("b", &tower(10))]);
    host.prepare("a");
    assert_eq!(host.run(), [Event::Facts("a".into()), Event::Load(0), Event::Load(0), show("a")]);
    let image = host.picture.clone().unwrap().image;
    host.prepare("b");
    host.run();
    assert_eq!(host.picture.unwrap().image, image);
}

#[test]
fn a_part_on_a_raft_is_read_twice_at_most() {
    let plain = tower_on_raft(10);
    let outlined = outline("TOWER", [0.0, 0.0], SIDE) + &plain;
    for (text, loads) in [(plain, 2), (outlined, 1)] {
        let mut expected = vec![Event::Facts("a".into())];
        expected.extend(vec![Event::Load(0); loads]);
        expected.push(show("a"));

        let mut host = Host::with(&[("a", &text)]);
        host.prepare("a");
        assert_eq!(host.run(), expected, "prepared");
        assert_eq!(host.whole_ink([15.0, 0.0], 2.6).unwrap().layer, 13);

        let mut host = Host::with(&[("a", &text)]);
        host.work.moment(ended(PrintState::Complete, "a"));
        assert_eq!(host.run(), expected, "finished");
    }
}

#[test]
fn a_print_on_a_raft_reads_again_only_for_its_first_layer() {
    let text = tower_on_raft(10);
    let mut host = Host::with(&[("a", &text)]);
    host.work.moment(heating("a"));
    assert_eq!(host.run(), [Event::Facts("a".into()), Event::Load(0), Event::Load(0), show("a")]);
    host.work.moment(printing("a", &text, 9, 1));
    assert_eq!(host.run(), [show("a")]);
}

#[test]
fn a_file_of_skirt_alone_is_drawn() {
    let text = "M83\n;LAYER:0\n;TYPE:SKIRT\nG1 Z0.2\nG1 X30 E1\nG1 Y30 E1\n";
    let mut host = Host::with(&[("a", text)]);
    host.prepare("a");
    assert_eq!(host.run(), [Event::Facts("a".into()), Event::Load(0), Event::Load(0), show("a")]);
}

/// Whatever the reason: measuring once more would come to the same and never end.
#[test]
fn a_whole_part_that_leaves_its_measured_room_gets_no_picture() {
    let text = tower_without_outline(10);
    let mut host = Host::with(&[("a", &text)]);
    host.prepare("a");
    assert_eq!(host.step(), Some(Some(Event::Facts("a".into()))));
    let mut extent = Extent::default();
    extent.add(&layers_of(&text)[0][..1], None);
    host.work.file.as_mut().unwrap().extent = Some(extent);

    assert_eq!(host.run(), [Event::Load(0), Event::ShowNone]);
    assert_eq!(host.run(), [], "it is not tried again");
}

#[test]
fn a_live_picture_that_fits_nowhere_is_given_up() {
    let text = towers_in_turn(10);
    let mut host = Host::with(&[("a", &text)]);
    host.files.get_mut("a").unwrap().0.height = Some(f32::NAN);
    host.work.moment(printing("a", &text, 15, 1));

    assert_eq!(host.run(), [Event::Facts("a".into()), Event::Load(0), Event::ShowNone]);
    assert_eq!(host.run(), [], "it is not tried again");
}

#[test]
fn moves_out_of_this_world_do_not_count() {
    let far = "9".repeat(40);
    let strays = format!("G1 X{far} Y{far} E1\nG1 X-{far} E1\n");
    let clean = tower_without_outline(10);
    let mut host = Host::with(&[("a", &clean.replace("M83\n", &format!("M83\n{strays}"))), ("b", &clean)]);
    host.prepare("a");
    host.run();
    let picture = host.picture.take().unwrap().image;
    host.prepare("b");
    host.run();
    assert!(picture == host.picture.unwrap().image);

    let strays_alone = format!("M83\nG1 Z0.2\n{strays}");
    let mut host = Host::with(&[("a", &strays_alone)]);
    host.prepare("a");
    assert_eq!(host.shows(), [Event::ShowNone], "prepared");
    let mut host = Host::with(&[("a", &strays_alone)]);
    host.work.moment(moment(PrintState::Printing, "a", 60, [0.0, 0.0]));
    assert_eq!(host.shows(), [Event::ShowNone], "printing");
}

#[test]
fn another_prepared_file_stops_the_first() {
    let mut host = Host::with(&[("a", &long_tower(20, 2)), ("b", &tower(5))]);
    host.prepare("a");
    while host.step() != Some(Some(Event::Load(0))) {}
    host.prepare("b");
    assert_eq!(host.run(), [Event::Facts("b".into()), Event::Load(0), show("b")]);
}

#[test]
fn moments_of_the_idle_printer_do_not_disturb_a_prepared_file() {
    let mut host = Host::with(&[("a", &tower(5))]);
    host.prepare("a");
    let mut events = Vec::new();
    while let Some(event) = host.step() {
        events.extend(event);
        host.work.moment(ended(PrintState::Standby, ""));
    }
    assert_eq!(events, [Event::Facts("a".into()), Event::Load(0), show("a")]);
}

#[test]
fn the_live_picture_follows_the_print() {
    let text = tower(10);
    let mut host = Host::with(&[("a", &text)]);
    host.work.moment(heating("a"));
    assert_eq!(host.run(), [Event::Facts("a".into()), Event::Load(0), show("a")]);
    assert_eq!(host.live_ink([15.0, 0.0], 0.2).unwrap().shade, Shade::Planned);

    host.work.moment(printing("a", &text, 0, 0));
    assert_eq!(host.shows(), [show("a")]);
    assert_matches!(host.live_ink([15.0, 0.0], 0.2).unwrap().shade, Shade::Lit(_));
    assert_eq!(host.live_ink([15.0, 30.0], 0.2).unwrap().shade, Shade::Planned);

    host.work.moment(printing("a", &text, 0, 0));
    assert_eq!(host.shows(), [], "nothing has changed");

    host.work.moment(printing("a", &text, 1, 3));
    assert_eq!(host.shows(), [show("a")]);
    assert_eq!(host.live_ink([15.0, 0.0], 0.4).unwrap().layer, 2);
    assert_two_layers_at_most();
}

#[test]
fn a_print_is_never_loaded_further_than_one_layer_ahead() {
    // About 1.5 layers per block.
    let text = long_tower(15, 10);
    let mut host = Host::with(&[("a", &text)]);
    host.work.moment(heating("a"));
    let mut loaded = 0;
    for layer in 0..15 {
        host.work.moment(printing("a", &text, layer, 1));
        for event in host.run() {
            if let Event::Load(offset) = event {
                loaded = offset;
            }
        }
        let next = layers_of(&text).get(layer + 1).map_or(text.len(), |lines| lines[3].end as usize);
        // The start of the layer after the next one shows where the next one ends.
        let until = text[next..].find("G1 Z").and_then(|at| Some(next + at + text[next + at..].find("E")?));
        assert!(loaded as usize <= until.unwrap_or(text.len()), "layer {layer}: block at {loaded}");
    }
    assert!(loaded > 0);
}

#[test]
fn the_picture_goes_on_while_the_next_layer_is_loading() {
    let text = long_tower(15, 10);
    let mut host = Host::with(&[("a", &text)]);
    host.work.moment(printing("a", &text, 0, 0));
    host.run();
    let mut stuck = None;
    for layer in 0..3 {
        host.work.moment(printing("a", &text, layer, 0));
        while stuck.is_none() {
            match host.work.step() {
                Step::Load(wanted) => stuck = Some((layer, wanted)),
                Step::Idle => break,
                _ => {}
            }
        }
    }
    let (layer, wanted) = stuck.unwrap();
    while host.work.step() != Step::Idle {}
    host.work.moment(printing("a", &text, layer, 1));
    assert_eq!(host.shows(), [show("a")], "the block is still on its way");
    host.work.block(&wanted, None);
    assert_matches!(host.work.step(), Step::Load(again) if again == wanted);
}

#[test]
fn who_joins_late_sees_nothing_before_all_up_to_now_is_drawn() {
    let text = long_tower(20, 3);
    let mut host = Host::with(&[("a", &text)]);
    host.work.moment(printing("a", &text, 15, 1));
    let events = host.run();
    assert_eq!(events.last(), Some(&show("a")));
    assert_eq!(events.iter().filter(|event| matches!(event, Event::Show(_) | Event::ShowNone)).count(), 1);
    assert_eq!(host.live_ink([15.0, 0.0], 3.2).unwrap().layer, 16);
    assert_two_layers_at_most();
}

#[test]
fn the_nozzle_shows_only_on_the_part() {
    let text = tower(3);
    let mut host = Host::with(&[("a", &text)]);
    let is_white = |host: &Host| {
        let pixels = &host.picture.as_ref().unwrap().image.pixels;
        pixels.chunks(4).any(|pixel| pixel == [0xFF; 4])
    };
    let on_part = printing("a", &text, 1, 1);
    host.work.moment(on_part.clone());
    host.run();
    assert!(is_white(&host));

    let parked = PrintMoment { state: PrintState::Paused, nozzle: [200.0, 200.0], ..on_part };
    host.work.moment(parked.clone());
    assert_eq!(host.shows(), [show("a")]);
    assert!(!is_white(&host));
    host.work.moment(PrintMoment { nozzle: [210.0, 200.0], ..parked });
    assert_eq!(host.shows(), []);
}

#[test]
fn another_file_than_the_prepared_one_is_printed() {
    let (a, b) = (long_tower(20, 2), tower(10));
    let mut host = Host::with(&[("a", &a), ("b", &b)]);
    host.prepare("a");
    while host.step() != Some(Some(Event::Load(0))) {}
    host.work.moment(heating("b"));
    assert_eq!(host.run(), [Event::Facts("b".into()), Event::Load(0), show("b")]);
    host.work.moment(printing("b", &b, 4, 2));
    assert_eq!(host.shows(), [show("b")]);
}

#[test]
fn a_shown_picture_of_another_file_is_taken_back_at_once() {
    let mut host = Host::with(&[("a", &tower(5)), ("b", &tower(5))]);
    host.prepare("a");
    host.run();
    host.work.moment(heating("b"));
    assert_eq!(host.run(), [Event::ShowNone, Event::Facts("b".into()), Event::Load(0), show("b")]);
}

#[test]
fn one_after_the_other_the_view_stops_at_the_first_drop() {
    let text = towers_in_turn(100);
    let mut host = Host::with(&[("a", &text)]);
    host.work.moment(printing("a", &text, 50, 1));
    host.run();
    let height = |host: &Host| host.live().sheet().place([0.0, 0.0], 0.0)[1];
    let travelled = height(&host);
    host.work.moment(printing("a", &text, 60, 1));
    host.run();
    assert!(height(&host) > travelled, "the stack sinks");

    host.work.moment(printing("a", &text, 100, 1));
    assert_eq!(host.run(), [Event::Load(0), show("a")], "read again for the other view");
    let fixed = height(&host);
    assert_eq!(host.live_ink([15.0, 0.0], 20.0).unwrap().layer, 100, "the finished tower stays in the picture");
    host.work.moment(printing("a", &text, 180, 1));
    assert_eq!(host.shows(), [show("a")]);
    assert_eq!(height(&host), fixed);
}

#[test]
fn one_after_the_other_is_known_from_the_start_if_the_file_was_read_before() {
    let text = towers_in_turn(100);
    let mut host = Host::with(&[("a", &text)]);
    host.prepare("a");
    host.run();
    host.work.order(Some(order(None)));
    host.work.moment(printing("a", &text, 10, 1));
    assert_eq!(host.shows(), [show("a")]);
    let place = host.live().sheet().place([0.0, 0.0], 0.0);
    host.work.moment(printing("a", &text, 150, 1));
    assert_eq!(host.run(), [show("a")], "nothing is read again");
    assert_eq!(host.live().sheet().place([0.0, 0.0], 0.0), place);
}

#[test]
fn after_a_filament_change_only_later_lines_have_the_new_colour() {
    let text = tower(10);
    let mut host = Host::with(&[("a", &text)]);
    let now = printing("a", &text, 4, 1);
    host.work.moment(now.clone());
    host.run();
    let before = host.live_ink([15.0, 0.0], 0.4).unwrap().filament;
    let red = host.live_colour([15.0, 0.0], 0.4);

    host.work.order(Some(coloured(None, &[YELLOW])));
    assert_eq!(host.run(), [show("a")]);
    // The current layer: its first wall is printed, the one at the back is still to come.
    assert_eq!(host.live_ink([15.0, 0.0], 1.0).unwrap().filament, before);
    assert_ne!(host.live_ink([15.0, 30.0], 1.0).unwrap().filament, before);

    host.work.moment(printing("a", &text, 6, 3));
    host.run();
    assert_eq!(host.live_ink([15.0, 0.0], 0.4).unwrap().filament, before);
    assert_eq!(host.live_colour([15.0, 0.0], 0.4), red);
    let yellow = Palette::new(&[RED, YELLOW]).full(1);
    assert_eq!(host.live_colour([15.0, 0.0], 1.4), yellow);
}

/// The colours as the app hands them on, for a printer without a changer and a file that asks for black.
/// `active` is the spool Moonraker books on; `spools` those Spoolman answers with, none in an outage.
fn by_spoolman(prepared: Option<&str>, active: Option<u32>, spools: &[(u32, Rgba)]) -> PictureOrder {
    let status = PrinterStatus::default();
    let spool = |(id, [red, green, blue, _]): &(u32, Rgba)| (*id, test_spool(*id, "PLA", 500.0, [*red, *green, *blue]));
    let spoolman = SpoolmanState {
        connected: !spools.is_empty(),
        active_spool_id: active,
        spools: spools.iter().map(spool).collect(),
        ..SpoolmanState::default()
    };
    let metadata = FileMetadata { filament_colors: vec!["#111111".into()], ..FileMetadata::default() };
    let tool_colours = tool_colours(Some(&metadata), &status, &lanes(&status, &spoolman), &Setup::default());
    PictureOrder { tool_colours, ..order(prepared) }
}

const SPOOLS: [(u32, Rgba); 2] = [(1, YELLOW), (2, BLUE)];

#[test]
fn an_outage_of_spoolman_is_no_change_of_filament() {
    let text = tower(10);
    let mut host = Host::with(&[("a", &text)]);
    host.work.order(Some(by_spoolman(Some("a"), Some(1), &SPOOLS)));
    host.run();
    host.work.order(Some(by_spoolman(None, Some(1), &SPOOLS)));
    host.work.moment(printing("a", &text, 4, 1));
    host.run();

    host.work.order(Some(by_spoolman(None, Some(1), &[])));
    assert_eq!(host.run(), [], "the picture stays as it is");
    host.work.moment(printing("a", &text, 6, 1));
    host.run();
    host.work.order(Some(by_spoolman(None, Some(1), &SPOOLS)));
    assert_eq!(host.run(), [], "it is the same spool");
    host.work.moment(printing("a", &text, 8, 1));
    host.run();

    let yellow = Palette::new(&[YELLOW]).full(0);
    assert_eq!([0.4, 1.2, 1.8].map(|z| host.live_colour([15.0, 0.0], z)), [yellow; 3]);
    // The active spool is cleared before the job counts as complete.
    host.work.order(Some(by_spoolman(None, None, &SPOOLS)));
    host.work.moment(ended(PrintState::Complete, "a"));
    assert_eq!(host.run(), [show("a")], "nothing is read again");
}

#[test]
fn an_outage_before_the_first_line_is_printed_changes_no_colour() {
    let text = tower(10);
    let mut host = Host::with(&[("a", &text)]);
    host.work.order(Some(by_spoolman(None, Some(1), &SPOOLS)));
    host.work.moment(heating("a"));
    host.run();

    host.work.order(Some(by_spoolman(None, Some(1), &[])));
    assert_eq!(host.run(), []);
    host.work.moment(printing("a", &text, 4, 1));
    host.run();
    assert_eq!(host.live_colour([15.0, 0.0], 0.4), Palette::new(&[YELLOW]).full(0));
}

#[test]
fn a_spool_known_only_after_the_first_picture_counts_for_everything() {
    let text = tower(10);
    let mut host = Host::with(&[("a", &text)]);
    host.work.order(Some(by_spoolman(None, Some(1), &[])));
    host.work.moment(printing("a", &text, 4, 1));
    host.run();

    host.work.order(Some(by_spoolman(None, Some(1), &SPOOLS)));
    assert_eq!(host.run(), [show("a")], "nothing is read again");
    host.work.moment(printing("a", &text, 6, 1));
    host.run();
    let yellow = Palette::new(&[YELLOW]).full(0);
    assert_eq!([0.4, 1.4].map(|z| host.live_colour([15.0, 0.0], z)), [yellow; 2]);
}

#[test]
fn another_spool_after_an_outage_is_a_change() {
    let text = tower(10);
    let mut host = Host::with(&[("a", &text)]);
    host.work.order(Some(by_spoolman(None, Some(1), &SPOOLS)));
    host.work.moment(printing("a", &text, 4, 3));
    host.run();
    host.work.order(Some(by_spoolman(None, Some(2), &[])));
    host.work.order(Some(by_spoolman(None, Some(2), &SPOOLS)));
    host.work.moment(printing("a", &text, 6, 1));
    host.run();

    let palette = Palette::new(&[YELLOW, BLUE]);
    assert_eq!([0.4, 1.4].map(|z| host.live_colour([15.0, 0.0], z)), [palette.full(0), palette.full(1)]);
}

#[test]
fn colours_that_become_known_before_the_first_picture_count_for_everything() {
    let text = long_tower(20, 2);
    let mut host = Host::new();
    host.add("a", &text, 1.0);
    host.work.order(Some(coloured(None, &[])));
    host.work.moment(printing("a", &text, 15, 1));
    for _ in 0..10 {
        host.step();
    }
    host.work.order(Some(coloured(None, &[BLUE])));
    assert_eq!(host.shows(), [show("a")]);
    assert_eq!(host.live_colour([15.0, 0.0], 0.6), Palette::new(&[BLUE]).full(0));
    assert_eq!(host.live_colour([15.0, 0.0], 3.2), Palette::new(&[BLUE]).full(0));
}

#[test]
fn a_tool_without_a_colour_is_drawn_as_unknown() {
    let text = tower(5).replace("M83\n", "M83\nT3\n");
    let mut host = Host::with(&[("a", &text)]);
    host.work.moment(printing("a", &text, 3, 1));
    host.run();
    let mut palette = Palette::new(&[RED]);
    let unknown = palette.add(UNKNOWN_FILAMENT);
    assert_eq!(host.live_colour([15.0, 0.0], 0.6), palette.full(unknown));
}

/// A tower as PrusaSlicer writes it, with a planned change to blue after layer 5.
pub(super) fn tower_with_colour_change() -> String {
    let mut text = outline("TOWER", [0.0, 0.0], SIDE) + "M83\n";
    for layer in 1..=20 {
        writeln!(text, ";LAYER_CHANGE\n;HEIGHT:0.2\nG1 Z{:.2}\n;TYPE:Perimeter", layer as f32 * 0.2).unwrap();
        if layer == 6 {
            text += ";COLOR_CHANGE,T0,#2EBDEF\n";
        }
        square(&mut text, [0.0, 0.0], SIDE);
    }
    text
}

#[test]
fn a_planned_colour_change_counts_until_another_spool_is_selected() {
    let text = tower_with_colour_change();
    let mut host = Host::with(&[("a", &text)]);
    host.work.moment(printing("a", &text, 9, 1));
    host.run();
    let red = Palette::new(&[RED]).full(0);
    let blue = host.live_colour([15.0, 0.0], 1.4);
    assert_eq!(host.live_colour([15.0, 0.0], 0.4), red);
    assert_ne!(blue, red);

    host.work.order(Some(coloured(None, &[YELLOW])));
    host.work.moment(printing("a", &text, 14, 1));
    host.run();
    assert_eq!(host.live_colour([15.0, 0.0], 0.4), red);
    assert_eq!(host.live_colour([15.0, 0.0], 1.4), blue);
    let later = host.live_colour([15.0, 0.0], 2.6);
    assert!(later != blue && later != red);
}

#[test]
fn a_file_written_anew_brings_its_own_colour_changes() {
    let text = tower_with_colour_change();
    let mut host = Host::with(&[("a", &text)]);
    host.work.moment(printing("a", &text, 9, 1));
    host.run();
    let blue = host.live_colour([15.0, 0.0], 1.8);

    let other = text.replace("2EBDEF", "FFEB31");
    host.add("a", &other, 2.0);
    host.work.facts("a", Some(facts_of("a", &other, 2.0)));
    host.run();
    assert_ne!(host.live_colour([15.0, 0.0], 1.8), blue);
}

#[test]
fn nothing_more_is_drawn_of_an_excluded_object() {
    let text = two_towers(20);
    let mut host = Host::with(&[("a", &text)]);
    // Object A is printed in this layer, B is to come.
    let now = printing("a", &text, 9, 3);
    host.work.moment(now.clone());
    host.run();
    assert_eq!(host.live_ink([55.0, 0.0], 2.0).unwrap().shade, Shade::Planned);

    host.work.moment(excluding(now, &["B"]));
    assert_eq!(host.run(), [Event::Load(0), show("a")], "what the planned lines covered is drawn again");
    assert_eq!(host.live_ink([55.0, 0.0], 1.8).unwrap().layer, 9);
    assert_ne!(host.live_ink([55.0, 0.0], 2.0).map(|ink| ink.layer), Some(10));

    host.work.moment(excluding(printing("a", &text, 14, 1), &["B"]));
    assert_eq!(host.shows(), [show("a")]);
    assert_eq!(host.live_ink([55.0, 0.0], 1.8).unwrap().layer, 9);
    assert_eq!(host.live_ink([55.0, 0.0], 2.8), None);
    assert_eq!(host.live_ink([15.0, 0.0], 2.8).unwrap().layer, 15, "walls are wide enough to cover the one below");

    host.work.moment(ended(PrintState::Complete, "a"));
    assert_eq!(host.shows(), [show("a")]);
    assert_eq!(host.whole_ink([55.0, 0.0], 1.8).unwrap().layer, 9);
    assert_eq!(host.whole_ink([55.0, 0.0], 3.0), None);
    assert_eq!(host.whole_ink([15.0, 0.0], 4.0).unwrap().layer, 20);
}

#[test]
fn an_exclusion_with_nothing_planned_reads_nothing_again() {
    let text = two_towers(20);
    let mut host = Host::with(&[("a", &text)]);
    let now = printing("a", &text, 9, 5);
    host.work.moment(now.clone());
    host.run();
    host.work.moment(excluding(now, &["A"]));
    assert!(!host.run().contains(&Event::Load(0)));
}

#[test]
fn an_object_excluded_before_joining_is_not_drawn_at_all() {
    let text = two_towers(20);
    let mut host = Host::with(&[("a", &text)]);
    host.work.moment(excluding(printing("a", &text, 9, 3), &["B"]));
    assert_eq!(host.shows(), [show("a")]);
    assert_eq!(host.live_ink([55.0, 0.0], 1.0), None);
    assert!(host.live_ink([15.0, 0.0], 1.0).is_some());
}

#[test]
fn after_the_print_the_kept_whole_part_is_shown_again() {
    let text = tower(10);
    let mut host = Host::with(&[("a", &text)]);
    host.prepare("a");
    host.run();
    let whole = host.picture.clone();
    host.work.order(Some(order(None)));
    host.work.moment(printing("a", &text, 5, 1));
    host.run();
    assert_ne!(host.picture, whole);

    host.work.moment(ended(PrintState::Complete, "a"));
    assert_eq!(host.run(), [show("a")], "nothing is read again");
    assert_eq!(host.picture, whole);
    // The spool is taken out after the print.
    host.work.order(Some(coloured(None, &[BLUE])));
    assert_eq!(host.run(), []);
}

#[test]
fn after_a_filament_change_the_finished_picture_is_drawn_anew() {
    let text = tower(20);
    let mut host = Host::with(&[("a", &text)]);
    host.prepare("a");
    host.run();
    host.work.order(Some(order(None)));
    host.work.moment(printing("a", &text, 9, 3));
    host.run();
    host.work.order(Some(coloured(None, &[YELLOW])));
    host.work.moment(printing("a", &text, 15, 3));
    host.run();
    host.work.moment(ended(PrintState::Complete, "a"));
    assert_eq!(host.run(), [Event::Load(0), show("a")]);
    let index = |z| host.whole_ink([15.0, 0.0], z).unwrap().filament;
    assert_ne!(index(1.0), index(3.0));

    host.work.order(Some(coloured(Some("a"), &[YELLOW])));
    assert_eq!(host.run(), [Event::Load(0), show("a")], "prepared again it is one colour");
}

#[test]
fn other_colours_of_a_prepared_file_need_no_reading() {
    let mut host = Host::with(&[("a", &tower(10)), ("b", &tower(10))]);
    host.prepare("a");
    host.run();
    host.work.order(Some(coloured(Some("a"), &[BLUE])));
    assert_eq!(host.run(), [show("a")]);
    let image = host.picture.clone().unwrap().image;
    host.work.order(Some(coloured(Some("b"), &[BLUE])));
    host.run();
    assert_eq!(host.picture.unwrap().image, image);
}

#[test]
fn a_cancelled_print_keeps_its_last_picture() {
    let text = tower(10);
    let mut host = Host::with(&[("a", &text)]);
    host.work.moment(printing("a", &text, 5, 1));
    host.run();
    let last = host.picture.clone();
    host.work.moment(ended(PrintState::Cancelled, "a"));
    assert_eq!(host.run(), []);

    host.work.order(Some(PictureOrder { place: PixelSize { width: 80, height: 80 }.into(), ..order(None) }));
    assert_eq!(host.run(), [Event::Load(0), show("a")], "another size is drawn up to the same place");
    assert_eq!(host.live_ink([15.0, 0.0], 1.2).unwrap().layer, 6);
    assert_eq!(host.live_ink([15.0, 30.0], 1.2).unwrap().shade, Shade::Planned);
    assert_ne!(host.picture, last);
}

#[test]
fn who_joins_after_the_cancel_sees_the_slicers_picture() {
    let mut host = Host::with(&[("a", &tower(10))]);
    host.work.moment(ended(PrintState::Cancelled, "a"));
    assert_eq!(host.run(), [Event::ShowNone]);
}

#[test]
fn who_joins_after_the_end_sees_the_whole_part() {
    let mut host = Host::with(&[("a", &tower(10))]);
    host.work.moment(ended(PrintState::Complete, "a"));
    assert_eq!(host.run(), [Event::Facts("a".into()), Event::Load(0), show("a")]);
}

#[test]
fn the_same_file_printed_again_starts_anew() {
    let text = two_towers(10);
    let mut host = Host::with(&[("a", &text)]);
    host.work.moment(printing("a", &text, 1, 3));
    host.run();
    host.work.moment(excluding(printing("a", &text, 5, 3), &["B"]));
    host.run();
    host.work.moment(ended(PrintState::Cancelled, "a"));
    host.run();
    host.work.moment(printing("a", &text, 8, 7));
    assert_eq!(host.shows(), [show("a")]);
    assert_eq!(host.live_ink([55.0, 0.0], 1.8).unwrap().layer, 9, "the exclusion was of the last print");
}

#[test]
fn another_size_is_read_again_while_the_old_picture_stays() {
    let text = tower(10);
    let mut host = Host::with(&[("a", &text)]);
    host.prepare("a");
    host.run();
    let larger = PixelSize { width: 120, height: 90 };
    host.work.order(Some(PictureOrder { place: larger.into(), ..order(Some("a")) }));
    assert_eq!(host.run(), [Event::Load(0), show("a")]);
    let image = &host.picture.as_ref().unwrap().image;
    assert_eq!((image.width, image.height), (120, 90));

    host.work.order(Some(PictureOrder { place: larger.into(), ..order(None) }));
    host.work.moment(printing("a", &text, 5, 1));
    host.run();
    host.work.order(Some(order(None)));
    assert_eq!(host.run(), [Event::Load(0), show("a")]);
    assert_eq!(host.picture.unwrap().image.width, SIZE.width);
}

#[test]
fn without_a_size_there_is_nothing_to_do() {
    let mut host = Host::with(&[("a", &tower(10))]);
    host.work.order(Some(PictureOrder { place: PixelSize { width: 0, height: 90 }.into(), ..order(Some("a")) }));
    assert_eq!(host.run(), []);
}

#[test]
fn a_part_that_outgrows_the_assumed_outline_is_read_again() {
    // The second half is twice as wide.
    let mut text = outline("TOWER", [0.0, 0.0], 15.0) + "M83\n";
    for layer in 1..=20 {
        writeln!(text, "G1 Z{:.2}", layer as f32 * 0.2).unwrap();
        square(&mut text, [0.0, 0.0], if layer <= 10 { 15.0 } else { SIDE });
    }
    let mut host = Host::with(&[("a", &text)]);
    host.work.moment(printing("a", &text, 5, 1));
    assert_eq!(host.run(), [Event::Facts("a".into()), Event::Load(0), show("a")]);
    host.work.moment(printing("a", &text, 9, 1));
    assert_eq!(host.run(), [Event::Load(0), show("a")]);
    host.work.moment(printing("a", &text, 15, 1));
    assert_eq!(host.run(), [show("a")]);
    let place = host.live().sheet().place([30.0, 30.0], 3.2);
    assert!(place.iter().all(|side| (0.0..544.0).contains(side)), "{place:?}");
}

#[test]
fn a_print_without_outlines_starts_with_what_is_known() {
    let text = tower_without_outline(10);
    let mut host = Host::with(&[("a", &text)]);
    host.work.moment(heating("a"));
    assert_eq!(host.run(), [Event::Facts("a".into()), Event::Load(0), Event::Load(0), show("a")]);
    host.work.moment(printing("a", &text, 7, 1));
    assert_eq!(host.run(), [show("a")]);
}

fn drawn_layers(text: &str) -> Vec<u16> {
    let mut host = Host::with(&[("a", text)]);
    host.prepare("a");
    host.run();
    host.work.whole.unwrap().sheet().drawn.clone()
}

#[test]
fn layers_nobody_would_see_are_left_out() {
    // 320 mm high and as wide as the bust of the spec, then 48 mm.
    let tall = drawn_layers(&(outline("BUST", [0.0, 0.0], 160.0) + &tower(1600)));
    assert!((350..=450).contains(&tall.len()), "{} of 1600", tall.len());
    assert!(tall.array_windows().all(|[before, after]| after - before <= 5));
    assert_eq!(tall.last(), Some(&1600));
    assert_eq!(drawn_layers(&tower(240)).len(), 240);
    assert_two_layers_at_most();
}

#[test]
fn a_layer_left_out_still_moves_the_reader() {
    // Relative moves: the layers climb only if each of them is carried out.
    let mut text = outline("TOWER", [0.0, 0.0], SIDE) + "M83\nG91\n";
    for _ in 0..1600 {
        text += "G1 Z0.2\nG1 X30 E1\nG1 Y30 E1\nG1 X-30 E1\nG1 Y-30 E1\n";
    }
    let mut host = Host::with(&[("a", &text)]);
    host.prepare("a");
    host.run();
    assert!(host.work.whole.as_ref().unwrap().sheet().drawn.len() < 1000);
    assert_eq!(host.whole_ink([15.0, 0.0], 320.0).unwrap().layer, 1600);
}

#[test]
fn a_bed_that_becomes_known_needs_no_reading() {
    let bed = Bed { min: BedPoint { x: -50.0, y: -50.0 }, max: BedPoint { x: 250.0, y: 250.0 } };
    let text = tower(10);
    for prepared in [Some("a"), None] {
        let mut host = Host::with(&[("a", &text)]);
        host.work.order(Some(order(prepared)));
        if prepared.is_none() {
            host.work.moment(printing("a", &text, 5, 1));
        }
        host.run();
        let clear = |host: &Host| {
            let image = &host.picture.as_ref().unwrap().image;
            image.pixels.chunks(4).filter(|pixel| pixel[3] == 0).count()
        };
        let clear_before = clear(&host);

        let with_bed = PictureOrder { bed: Some(bed), ..order(prepared) };
        host.work.order(Some(with_bed.clone()));
        assert_eq!(host.run(), [show("a")]);
        assert!(clear(&host) < clear_before);
        host.work.order(Some(with_bed));
        assert_eq!(host.run(), []);
    }
}

#[test]
fn a_print_joined_late_leaves_layers_out_but_not_the_current_one() {
    let text = tower(1600);
    let mut host = Host::with(&[("a", &text)]);
    host.work.order(Some(PictureOrder { place: PixelSize { width: 30, height: 30 }.into(), ..order(None) }));
    host.work.moment(printing("a", &text, 1500, 1));
    host.run();
    let drawn = &host.live().sheet().drawn;
    assert!(drawn.len() < 1400, "{}", drawn.len());
    assert_eq!(drawn.last(), Some(&1501));
    host.work.moment(printing("a", &text, 1501, 1));
    host.run();
    assert_eq!(host.live().sheet().drawn.last(), Some(&1502));
}

#[test]
fn a_file_without_metadata_is_drawn_when_they_are_there() {
    let text = tower(10);
    let mut host = Host::new();
    host.prepare("a");
    assert_eq!(host.run(), [Event::Facts("a".into()), Event::ShowNone]);
    host.add("a", &text, 1.0);
    assert_eq!(host.run(), [], "nobody asks again");
    host.work.facts("a", Some(facts_of("a", &text, 1.0)));
    assert_eq!(host.run(), [Event::Load(0), show("a")]);

    host.work.facts("a", Some(facts_of("a", &text, 1.0)));
    assert_eq!(host.run(), [], "the same facts change nothing");
    host.add("a", &tower(20), 2.0);
    host.work.facts("a", Some(facts_of("a", &tower(20), 2.0)));
    assert_eq!(host.run(), [Event::Load(0), show("a")], "written anew");
    host.work.facts("a", None);
    assert_eq!(host.run(), [Event::ShowNone], "deleted");
}

#[test]
fn a_file_that_changes_during_the_print_is_read_again() {
    let text = tower(10);
    let mut host = Host::with(&[("a", &text)]);
    host.work.moment(printing("a", &text, 5, 1));
    host.run();
    host.add("a", &text, 2.0);
    host.work.facts("a", Some(facts_of("a", &text, 2.0)));
    assert_eq!(host.run(), [Event::Load(0), show("a")]);
}

#[test]
fn a_layer_that_is_too_large_ends_it_once() {
    let mut text = String::from("M83\nG1 Z0.2\n");
    for index in 0..MAX_LAYER_LINES + 2 {
        writeln!(text, "G1 X{} E1", index % 2).unwrap();
    }
    let mut host = Host::new();
    let facts = FileFacts { height: Some(0.2), ..facts_of("a", "", 1.0) };
    host.files.insert("a".into(), (FileFacts { size: text.len() as u64, ..facts }, text.into_bytes()));
    host.prepare("a");
    assert_eq!(host.shows(), [Event::ShowNone]);
    assert_eq!(host.run(), []);
    host.work.order(Some(order(None)));
    host.work.moment(heating("a"));
    assert_eq!(host.run(), [], "it is not tried again");
}

#[test]
fn a_file_that_extrudes_nothing_has_no_picture() {
    let mut host = Host::with(&[("a", "G28\nG1 X10 Y10\n"), ("empty", "")]);
    host.prepare("a");
    assert_eq!(host.shows(), [Event::ShowNone]);
    host.prepare("empty");
    assert_eq!(host.shows(), [Event::ShowNone]);
    let mut host = Host::with(&[("a", "G28\nG1 X10 Y10\n")]);
    host.work.moment(heating("a"));
    assert_eq!(host.shows(), [Event::ShowNone]);
    assert_eq!(host.run(), []);
}

#[test]
fn without_an_order_the_picture_is_taken_back() {
    let text = tower(10);
    let mut host = Host::with(&[("a", &text)]);
    host.work.moment(printing("a", &text, 5, 1));
    host.run();
    host.work.order(None);
    assert_eq!(host.run(), [Event::ShowNone]);
    host.work.order(Some(order(None)));
    assert_eq!(host.run(), [Event::Facts("a".into()), Event::Load(0), show("a")]);
}
