//! For looking at and measuring, not run by default. Needs the environment variable `GCODE_DIR` with OrcaSlicer files
//! and writes the pictures into `TMPDIR`:
//! `GCODE_DIR=… TMPDIR=… cargo test --release -p sailhand-core real_files -- --ignored --nocapture --test-threads 1`

use super::*;
use crate::color::parse_hex;
use crate::domain::print_picture::{Covered, PixelSize};
use crate::sources::gcode_file::{Dialect, GcodeReader, Line, LineKind, ReadOptions};
use crate::sources::klipper::BedPoint;
use std::fs::{self, File as DiskFile};
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// The print page at 800x480 with lanes.
const JOB: PicturePlace =
    PicturePlace { size: PixelSize { width: 596, height: 360 }, covered: Covered { top: 34, right: 162 } };

fn doubled(place: PicturePlace) -> PicturePlace {
    let PicturePlace { size, covered } = place;
    PicturePlace {
        size: PixelSize { width: 2 * size.width, height: 2 * size.height },
        covered: Covered { top: 2 * covered.top, right: 2 * covered.right },
    }
}

struct RealFile {
    path: PathBuf,
    facts: FileFacts,
    tool_colours: Vec<ToolColour>,
}

impl RealFile {
    fn open(name: &str) -> Self {
        let path = PathBuf::from(std::env::var("GCODE_DIR").expect("GCODE_DIR")).join(format!("{name}.gcode"));
        let size = fs::metadata(&path).unwrap().len();
        let mut ends = String::new();
        for from in [0, size.saturating_sub(200_000)] {
            ends += &String::from_utf8_lossy(&read_at(&path, from, 200_000));
        }
        let value = |key: &str| ends.lines().find_map(|line| line.strip_prefix(&format!("; {key}"))?.get(1..));
        let colors = value("filament_colour =").unwrap();
        let facts = FileFacts {
            filename: name.into(),
            size,
            modified: 1.0,
            dialect: Dialect::Orca,
            height: value("max_z_height:").and_then(|height| height.trim().parse().ok()),
            layer_height: Some(0.2),
            filament_diameter: 1.75,
            filament_colors: colors.split(';').map(|hex| parse_hex(hex.trim())).collect(),
        };
        let colour = |hex: &str| parse_hex(hex.trim()).map_or(ToolColour::Unknown, ToolColour::Sliced);
        Self { path, facts, tool_colours: colors.split(';').map(colour).collect() }
    }

    fn order(&self, prepared: bool, place: PicturePlace) -> PictureOrder {
        PictureOrder {
            place,
            prepared: prepared.then(|| self.facts.filename.clone()),
            tool_colours: self.tool_colours.clone(),
            bed: Some(Bed { min: BedPoint { x: 0.0, y: 0.0 }, max: BedPoint { x: 300.0, y: 300.0 } }),
            ahead: Vec::new(),
            is_ahead_resting: false,
        }
    }

    /// The print at a share of its height, in the middle of the layer.
    fn moment_at(&self, share: f32) -> PrintMoment {
        self.moment_where(|layer| {
            let is_there = layer[0].z >= self.facts.height.unwrap() * share;
            is_there.then(|| layer[layer.len() * 6 / 10])
        })
    }

    fn moment_where(&self, pick: impl Fn(&[Line]) -> Option<Line>) -> PrintMoment {
        let options =
            ReadOptions { dialect: Dialect::Orca, filament_diameter: 1.75, layer_height: self.facts.layer_height };
        let mut reader = GcodeReader::new(options);
        reader.push(&fs::read(&self.path).unwrap());
        reader.finish();
        let line = std::iter::from_fn(|| reader.next_layer().unwrap()).find_map(|layer| pick(&layer.lines)).unwrap();
        PrintMoment {
            state: PrintState::Printing,
            filename: self.facts.filename.clone(),
            file_position: line.end.into(),
            nozzle: line.to,
            excluded: Vec::new(),
        }
    }
}

fn read_at(path: &PathBuf, offset: u64, length: usize) -> Vec<u8> {
    let mut file = DiskFile::open(path).unwrap();
    file.seek(SeekFrom::Start(offset)).unwrap();
    let mut data = Vec::with_capacity(length);
    file.take(length as u64).read_to_end(&mut data).unwrap();
    data
}

struct Drawn {
    picture: PrintPicture,
    /// Without loading the blocks.
    work: Duration,
    longest_step: Duration,
    /// Of the step that made the last picture.
    picture_step: Duration,
}

fn run(work: &mut PictureWork, file: &RealFile) -> Drawn {
    let (mut total, mut longest, mut picture_step, mut newest) = (Duration::ZERO, Duration::ZERO, Duration::ZERO, None);
    loop {
        let started = Instant::now();
        let step = work.step();
        let took = started.elapsed();
        total += took;
        longest = longest.max(took);
        match step {
            Step::Idle => break,
            Step::Worked | Step::Drawn { .. } => {}
            Step::Recall(_) => _ = work.recalled(None),
            Step::Keep(_) => {}
            Step::Facts(name) => work.facts(&name, Some(file.facts.clone())),
            Step::Load(wanted) => {
                let data = read_at(&file.path, wanted.offset, wanted.length as usize);
                work.block(&wanted, Some(data));
            }
            Step::Show(picture) => {
                newest = picture;
                picture_step = took;
            }
        }
    }
    Drawn { picture: newest.expect("a picture"), work: total, longest_step: longest, picture_step }
}

/// On black ground, as the page shows it.
fn save(name: &str, image: &PictureImage) {
    let on_black = |pixel: &[u8]| {
        let alpha = f32::from(pixel[3]) / 255.0;
        [pixel[0], pixel[1], pixel[2]].map(|channel| (f32::from(channel) * alpha) as u8)
    };
    let pixels = image.pixels.chunks(4).flat_map(on_black).collect();
    let path = std::env::temp_dir().join(format!("{name}.png"));
    image::RgbImage::from_raw(image.width, image.height, pixels).unwrap().save(&path).unwrap();
    println!("{}", path.display());
}

fn whole(file: &RealFile, place: PicturePlace) -> Drawn {
    let mut work = PictureWork::new();
    work.order(Some(file.order(true, place)));
    run(&mut work, file)
}

fn live(file: &RealFile, moment: PrintMoment, place: PicturePlace) -> Drawn {
    let mut work = PictureWork::new();
    work.order(Some(file.order(false, place)));
    work.moment(moment);
    run(&mut work, file)
}

#[test]
#[ignore = "needs real files"]
fn pictures_of_real_files() {
    for name in ["benchy", "box", "deer", "vegeta", "multi", "support", "greys", "eleven"] {
        let file = RealFile::open(name);
        save(&format!("{name}-whole"), &whole(&file, JOB).picture.image);
        save(&format!("{name}-live"), &live(&file, file.moment_at(0.6), JOB).picture.image);
    }
}

#[test]
#[ignore = "needs real files"]
fn the_first_layer_of_a_real_file_with_a_brim() {
    let file = RealFile::open("benchy");
    for (name, share) in [("brim", 0.3), ("first-layer", 0.8)] {
        let moment = file.moment_where(|layer| {
            let part = layer.iter().filter(|line| line.kind == LineKind::Part);
            part.clone().nth((part.count() as f32 * share) as usize).copied()
        });
        save(&format!("benchy-{name}"), &live(&file, moment, JOB).picture.image);
    }
}

/// The hardest case for the plate.
#[test]
#[ignore = "needs real files"]
fn black_filament_of_real_files() {
    for name in ["benchy", "deer"] {
        let file = RealFile { tool_colours: vec![ToolColour::Sliced([0, 0, 0, 0xFF])], ..RealFile::open(name) };
        for (part, share) in [("start", 0.0), ("live", 0.6)] {
            let moment = file.moment_at(share);
            let mut work = PictureWork::new();
            work.order(Some(file.order(false, JOB)));
            work.moment(moment.clone());
            let drawn = run(&mut work, &file);
            save(&format!("{name}-black-{part}"), &drawn.picture.image);
            // The nozzle alone has moved: the bed is not drawn again.
            work.moment(PrintMoment { nozzle: moment.nozzle.map(|side| side + 0.5), ..moment });
            let next = run(&mut work, &file);
            let [first, next] = [drawn, next].map(|drawn| drawn.picture_step.as_secs_f32() * 1000.0);
            println!("{name}: first picture {first:.2} ms, next one {next:.2} ms");
        }
    }
}

#[test]
#[ignore = "needs real files"]
fn an_excluded_object_of_a_real_file() {
    let file = RealFile::open("support");
    let text = fs::read_to_string(&file.path).unwrap();
    let object = text.lines().find_map(|line| line.strip_prefix("EXCLUDE_OBJECT_DEFINE NAME=")).unwrap();
    let object = object.split(' ').next().unwrap().to_uppercase();

    let mut work = PictureWork::new();
    work.order(Some(file.order(false, JOB)));
    work.moment(file.moment_at(0.3));
    run(&mut work, &file);
    let excluded = vec![object];
    work.moment(PrintMoment { excluded: excluded.clone(), ..file.moment_at(0.31) });
    run(&mut work, &file);
    let later = PrintMoment { excluded: excluded.clone(), ..file.moment_at(0.6) };
    work.moment(later.clone());
    save("support-excluded-live", &run(&mut work, &file).picture.image);
    work.moment(PrintMoment { state: PrintState::Complete, ..later });
    save("support-excluded-finished", &run(&mut work, &file).picture.image);
}

/// Of every file in the folder.
#[test]
#[ignore = "needs real files"]
fn size_and_time_of_kept_drawings() {
    let folder = std::env::var("GCODE_DIR").expect("GCODE_DIR");
    let names = fs::read_dir(folder).unwrap().filter_map(|file| {
        let path = file.unwrap().path();
        path.extension().is_some_and(|extension| extension == "gcode").then(|| path.file_stem().unwrap().to_owned())
    });
    for name in names {
        let file = RealFile::open(name.to_str().unwrap());
        for place in [JOB, doubled(JOB)] {
            let mut work = PictureWork::with_archive();
            work.order(Some(file.order(true, place)));
            let (keepsake, packing) = kept_by(&mut work, &file);
            save(
                &format!("{}-{}-portrait", name.display(), place.size.width),
                &keepsake.portrait.as_ref().unwrap().image,
            );
            let started = Instant::now();
            assert!(kept::unpacked(&keepsake.drawing, &file.facts, place).unwrap().whole.is_some());
            println!(
                "{name:?} {}: drawing {} kB, portrait {} kB, packed in {:.0} ms, unpacked in {:.0} ms",
                place.size.width,
                keepsake.drawing.len() / 1000,
                keepsake.portrait.unwrap().bytes.len() / 1000,
                packing.as_secs_f32() * 1000.0,
                started.elapsed().as_secs_f32() * 1000.0,
            );
        }
    }
}

fn kept_by(work: &mut PictureWork, file: &RealFile) -> (Keepsake, Duration) {
    loop {
        let started = Instant::now();
        match work.step() {
            Step::Keep(keepsake) => return (*keepsake, started.elapsed()),
            Step::Facts(name) => work.facts(&name, Some(file.facts.clone())),
            Step::Load(wanted) => {
                let data = read_at(&file.path, wanted.offset, wanted.length as usize);
                work.block(&wanted, Some(data));
            }
            Step::Idle => panic!("nothing was kept"),
            _ => {}
        }
    }
}

/// Run it alone: the peak is that of the whole process.
#[test]
#[ignore = "needs real files"]
fn time_and_memory_of_real_files() {
    let before = memory("VmRSS");
    for place in [JOB, doubled(JOB)] {
        for name in ["benchy", "eleven", "big", "vegeta"] {
            let file = RealFile::open(name);
            let drawn = whole(&file, place);
            let [work, step, picture] =
                [drawn.work, drawn.longest_step, drawn.picture_step].map(|time| time.as_secs_f32() * 1000.0);
            let peak = memory("VmHWM") - before;
            println!(
                "{name} {}: {work:.0} ms, longest step {step:.2} ms, picture {picture:.2} ms, peak so far +{peak:.1} MB",
                place.size.width
            );
        }
    }
}

/// In MB; 0 where the system does not tell.
fn memory(key: &str) -> f32 {
    let status = fs::read_to_string("/proc/self/status").unwrap_or_default();
    let line = status.lines().find(|line| line.starts_with(key)).unwrap_or_default();
    line.split_whitespace().nth(1).and_then(|size| size.parse::<f32>().ok()).unwrap_or_default() / 1024.0
}
