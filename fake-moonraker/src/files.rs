//! Virtual G-code files with their text, metadata and thumbnail.

use crate::gcode_text::{self, BOAT_LAYERS, CUBE_LAYERS, LONG_JOB_LAYERS, PrintText, UNREAD_LAYERS};
use crate::print_objects::Definitions;
use crate::sliced_file::SlicedFile;
use serde_json::{Value, json};
use std::borrow::Cow;

const PLACEHOLDER_SIZE: u32 = 300;
/// Seconds between a file and its next version; any value will do.
const REWRITTEN_AFTER: f64 = 60.0;
/// Layer height of every fake file; the first layer is as high.
pub const LAYER_HEIGHT: f64 = 0.2;
/// The nozzle of the fake printer (`nozzle_diameter` of its extruders, mm) and what most files are sliced for.
pub const NOZZLE_DIAMETER: f64 = 0.4;
/// What `long_job.gcode` is sliced for (mm), and its first layer nozzle temperature (°C, above the extruder's `max_temp`).
const WIDE_NOZZLE_DIAMETER: f64 = 0.6;
const HOT_FIRST_LAYER_TEMPERATURE: f64 = 310.0;

/// The benchy's thumbnails as preFlight 1.4.1 rendered them in Sailhand's accent colour, so screenshots show a real
/// print preview. #3DBenchy (3DBenchy.com) is licensed CC0 1.0.
const BENCHY_THUMBNAILS: [(u32, u32, &[u8]); 3] = [
    (32, 32, include_bytes!("../assets/benchy-32x32.png")),
    (300, 300, include_bytes!("../assets/benchy-300x300.png")),
    (400, 300, include_bytes!("../assets/benchy-400x300.png")),
];

/// A thumbnail image as Moonraker serves it from `.thumbs/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ThumbnailImage {
    Png(&'static [u8]),
    Svg(String),
}

impl ThumbnailImage {
    pub fn content_type(&self) -> &'static str {
        match self {
            Self::Png(_) => "image/png",
            Self::Svg(_) => "image/svg+xml",
        }
    }

    pub fn into_bytes(self) -> Cow<'static, [u8]> {
        match self {
            Self::Png(bytes) => Cow::Borrowed(bytes),
            Self::Svg(text) => Cow::Owned(text.into_bytes()),
        }
    }

    fn len(&self) -> usize {
        match self {
            Self::Png(bytes) => bytes.len(),
            Self::Svg(text) => text.len(),
        }
    }
}

#[derive(Debug, Clone)]
struct Thumbnail {
    width: u32,
    height: u32,
    image: ThumbnailImage,
}

#[derive(Debug, Clone)]
pub struct GcodeFile {
    pub path: String,
    /// The demo file whose text and properties it has; another one after [`Catalog::rewrite`].
    content: String,
    pub modified: f64,
    pub estimated_time: f64,
    /// Print duration of the last completed print; `None` if the file was never printed.
    pub last_print_duration: Option<f64>,
    pub layer_count: u32,
    /// A real file in place of the generated text.
    sliced: Option<&'static SlicedFile>,
    pub first_layer_extruder_temperature: f64,
    pub first_layer_bed_temperature: f64,
    /// `nozzle_diameter` of the slicer's profile in mm.
    pub nozzle_diameter: f64,
    /// Moonraker has no metadata of the file (`server.files.metadata` fails), e.g. while it is still being read.
    pub has_metadata: bool,
}

impl GcodeFile {
    fn sample(path: &str, modified: f64, estimated_time: f64, layer_count: u32) -> Self {
        Self {
            path: path.to_owned(),
            content: path.to_owned(),
            modified,
            estimated_time,
            last_print_duration: None,
            layer_count,
            sliced: None,
            first_layer_extruder_temperature: 210.0,
            first_layer_bed_temperature: 60.0,
            nozzle_diameter: NOZZLE_DIAMETER,
            has_metadata: true,
        }
    }

    fn sliced_as(self, file: &'static SlicedFile) -> Self {
        Self {
            estimated_time: file.estimated_time,
            last_print_duration: Some(file.estimated_time),
            layer_count: file.layer_count,
            sliced: Some(file),
            ..self
        }
    }

    /// The top of the `layer` (from 1) in mm.
    pub fn layer_top(&self, layer: u32) -> f64 {
        let (first, others) = self.layer_heights();
        first + f64::from(layer.max(1) - 1) * others
    }

    /// Of the first layer and the others, in mm.
    fn layer_heights(&self) -> (f64, f64) {
        self.sliced.map_or((LAYER_HEIGHT, LAYER_HEIGHT), |file| (file.first_layer_height, file.layer_height))
    }

    fn without_metadata(mut self) -> Self {
        self.has_metadata = false;
        self
    }

    /// Sliced for another nozzle than the printer's and with a first layer above its `max_temp`, so that the print
    /// page shows its hints. Moonraker's `metadata.py` reports `nozzle_diameter` and `first_layer_extr_temp` from the
    /// slicer's G-code comments; the values are made up.
    fn sliced_beyond_the_printer(mut self) -> Self {
        self.nozzle_diameter = WIDE_NOZZLE_DIAMETER;
        self.first_layer_extruder_temperature = HOT_FIRST_LAYER_TEMPERATURE;
        self
    }

    fn printed(mut self, print_duration: f64) -> Self {
        self.last_print_duration = Some(print_duration);
        self
    }

    /// Weight per filament; the long job is printed in two materials.
    fn filament_weights(&self) -> Vec<f64> {
        let total = self.filament_total() * 0.003;
        if self.content == "long_job.gcode" { vec![total * 0.4, 55.0] } else { vec![total] }
    }

    fn filament_temps(&self) -> Vec<u32> {
        if self.content == "long_job.gcode" { vec![210, 235] } else { vec![210] }
    }

    fn filament_colors(&self) -> Vec<&'static str> {
        if self.content == "long_job.gcode" { vec!["#E6261F", "#2E7D32"] } else { vec!["#E6261F"] }
    }

    /// What the slicer defined for `exclude_object`: the cube was sliced with label objects off, the long job by a
    /// slicer that only names them.
    pub fn object_definitions(&self) -> Definitions {
        if self.sliced.is_some() {
            return Definitions::None;
        }
        match self.content.as_str() {
            "calibration_cube.gcode" => Definitions::None,
            "long_job.gcode" => Definitions::NamesOnly,
            _ => Definitions::Located,
        }
    }

    pub fn filament_total(&self) -> f64 {
        self.sliced.map_or(self.estimated_time * 2.5, |file| file.filament_total)
    }

    /// The G-code as `GET /server/files/gcodes/<file>` serves it.
    pub fn text(&self) -> &'static str {
        &self.print_text().text
    }

    pub fn print_text(&self) -> &'static PrintText {
        self.sliced.map_or_else(|| gcode_text::of(&self.content), |file| &file.text)
    }

    fn size(&self) -> u64 {
        self.text().len() as u64
    }

    /// As Moonraker names it (`metadata.py`); it says how the comments of the text are meant.
    fn slicer(&self) -> &str {
        if let Some(file) = self.sliced {
            return &file.slicer;
        }
        if self.content == "calibration_cube.gcode" { "Cura" } else { "OrcaSlicer" }
    }

    fn stem(&self) -> &str {
        self.path.trim_suffix(".gcode")
    }

    /// The benchy has real slicer thumbnails, the cube was sliced without any (the screen shows its own placeholder),
    /// the long job has an SVG with its name.
    fn thumbnail_images(&self) -> Vec<Thumbnail> {
        match self.content.as_str() {
            "benchy.gcode" => BENCHY_THUMBNAILS
                .iter()
                .map(|&(width, height, png)| Thumbnail { width, height, image: ThumbnailImage::Png(png) })
                .collect(),
            "calibration_cube.gcode" => Vec::new(),
            _ => {
                let image = ThumbnailImage::Svg(self.placeholder_svg());
                vec![Thumbnail { width: PLACEHOLDER_SIZE, height: PLACEHOLDER_SIZE, image }]
            }
        }
    }

    fn thumbnail_path(&self, thumbnail: &Thumbnail) -> String {
        format!(".thumbs/{}-{}x{}.png", self.stem(), thumbnail.width, thumbnail.height)
    }

    /// The thumbnails as Moonraker lists them, the path under `path_key`.
    fn thumbnail_entries(&self, path_key: &str) -> Value {
        let entries = self.thumbnail_images().into_iter().map(|thumbnail| {
            json!({
                "width": thumbnail.width,
                "height": thumbnail.height,
                "size": thumbnail.image.len(),
                path_key: self.thumbnail_path(&thumbnail),
            })
        });
        Value::Array(entries.collect())
    }

    fn placeholder_svg(&self) -> String {
        format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="{size}" height="{size}" viewBox="0 0 {size} {size}"><rect width="{size}" height="{size}" fill="#2a2f36"/><text x="{middle}" y="{middle}" font-size="24" fill="#9aa0a6" text-anchor="middle">{label}</text></svg>"##,
            size = PLACEHOLDER_SIZE,
            middle = PLACEHOLDER_SIZE / 2,
            label = self.stem(),
        )
    }

    pub fn list_entry(&self) -> Value {
        json!({ "path": self.path, "modified": self.modified, "size": self.size(), "permissions": "rw" })
    }

    /// `server.files.thumbnails` answers a file without metadata with an empty list (Moonraker file_manager.py
    /// `_handle_list_thumbs`, `if metadata is None: return []`).
    pub fn thumbnails(&self) -> Value {
        if self.has_metadata { self.thumbnail_entries("thumbnail_path") } else { json!([]) }
    }

    /// `None` for a file without metadata: Moonraker raises error 404 "Metadata not available for <file>"
    /// (file_manager.py `_handle_metadata_request`), which the JSON-RPC layer sends as -32601 (common.py
    /// `JsonRPC.execute_method`, `if code == 404: code = -32601`).
    pub fn metadata(&self) -> Option<Value> {
        self.has_metadata.then(|| self.full_metadata())
    }

    fn full_metadata(&self) -> Value {
        json!({
            "filename": self.path,
            "size": self.size(),
            "modified": self.modified,
            "slicer": self.slicer(),
            "slicer_version": "1.0.0",
            "estimated_time": self.estimated_time,
            "layer_count": self.layer_count,
            "layer_height": self.layer_heights().1,
            "first_layer_height": self.layer_heights().0,
            "object_height": self.layer_top(self.layer_count),
            "nozzle_diameter": self.nozzle_diameter,
            // Moonraker reports several filaments as a JSON list in text, one as the plain value.
            "filament_name": if self.content == "long_job.gcode" { r#"["Fake PLA", "Fake PETG"]"# } else { "Fake PLA" },
            "filament_type": if self.content == "long_job.gcode" { r#"["PLA", "PETG"]"# } else { "PLA" },
            "filament_total": self.filament_total(),
            "filament_weight_total": self.filament_weights().iter().sum::<f64>(),
            "filament_weights": self.filament_weights(),
            "filament_temps": self.filament_temps(),
            "filament_colors": self.filament_colors(),
            "referenced_tools": (0..self.filament_weights().len()).collect::<Vec<_>>(),
            "first_layer_extr_temp": self.first_layer_extruder_temperature,
            "first_layer_bed_temp": self.first_layer_bed_temperature,
            "gcode_start_byte": 0,
            "gcode_end_byte": self.size(),
            "job_id": null,
            "print_start_time": null,
            "uuid": format!("fake-{}", self.stem()),
            "thumbnails": self.thumbnail_entries("relative_path"),
        })
    }
}

#[derive(Debug, Clone)]
pub struct Catalog {
    files: Vec<GcodeFile>,
}

impl Catalog {
    pub fn demo() -> Self {
        Self {
            files: vec![
                GcodeFile::sample("calibration_cube.gcode", 1_700_000_000.0, 1_500.0, CUBE_LAYERS).printed(1_380.0),
                GcodeFile::sample("benchy.gcode", 1_700_200_000.0, 7_200.0, BOAT_LAYERS).printed(7_650.0),
                GcodeFile::sample("long_job.gcode", 1_700_100_000.0, 36_000.0, LONG_JOB_LAYERS)
                    .sliced_beyond_the_printer(),
                GcodeFile::sample("unread.gcode", 1_700_300_000.0, 600.0, UNREAD_LAYERS).without_metadata(),
            ],
        }
    }

    /// `benchy.gcode` as a real sliced file.
    pub fn slice_benchy(&mut self, sliced: &'static SlicedFile) {
        for file in self.files.iter_mut().filter(|file| file.path == "benchy.gcode") {
            *file = file.clone().sliced_as(sliced);
        }
    }

    pub fn find(&self, path: &str) -> Option<&GcodeFile> {
        self.files.iter().find(|file| file.path == path)
    }

    /// `server.files.delete_file`: false if there is no such file.
    pub fn remove(&mut self, path: &str) -> bool {
        let before = self.files.len();
        self.files.retain(|file| file.path != path);
        self.files.len() != before
    }

    /// The file `path` as if uploaded again, or changed by one of Moonraker's file processors: it gets the text and the
    /// metadata of the demo file `like` and a later time. `None` if one of them does not exist.
    pub fn rewrite(&mut self, path: &str, like: &str) -> Option<&GcodeFile> {
        let like = self.find(like)?.clone();
        let file = self.files.iter_mut().find(|file| file.path == path)?;
        *file = GcodeFile { path: file.path.clone(), modified: file.modified + REWRITTEN_AFTER, ..like };
        Some(file)
    }

    pub fn list(&self) -> Value {
        Value::Array(self.files.iter().map(GcodeFile::list_entry).collect())
    }

    /// Job history, newest first: a completed job for every printed file, a newer cancelled one for the benchy and a
    /// failed one for the long job (Klipper shut down), older than the benchy's so the newest job stays cancelled.
    pub fn history(&self) -> Value {
        let completed = self.files.iter().filter_map(|file| {
            let duration = file.last_print_duration?;
            Some(json!({
                "job_id": format!("{:06X}", file.modified as u64),
                "filename": file.path,
                "status": "completed",
                "start_time": file.modified + 60.0,
                "end_time": file.modified + 60.0 + duration,
                "print_duration": duration,
                "total_duration": duration + 240.0,
                "filament_used": file.filament_total() * 0.97,
                "exists": true,
                "auxiliary_data": [{ "provider": "spoolman", "name": "spool_ids", "value": [1], "description": "Spool IDs used", "units": null }],
            }))
        });
        let cancelled = json!({
            "job_id": "0000FF",
            "filename": "benchy.gcode",
            "status": "cancelled",
            "start_time": 1_700_300_000.0,
            "end_time": 1_700_300_600.0,
            "print_duration": 580.0,
            "total_duration": 600.0,
            "filament_used": 1_400.0,
            "exists": true,
        });
        let failed = json!({
            "job_id": "0000FE",
            "filename": "long_job.gcode",
            "status": "klippy_shutdown",
            "start_time": 1_700_150_000.0,
            "end_time": 1_700_150_900.0,
            "print_duration": 840.0,
            "total_duration": 900.0,
            "filament_used": 2_100.0,
            "exists": true,
        });
        let jobs: Vec<Value> = [cancelled, failed].into_iter().chain(completed).collect();
        json!({ "count": jobs.len(), "jobs": jobs })
    }

    pub fn thumbnail(&self, thumbnail_path: &str) -> Option<ThumbnailImage> {
        self.files.iter().find_map(|file| {
            file.thumbnail_images()
                .into_iter()
                .find(|thumbnail| file.thumbnail_path(thumbnail) == thumbnail_path)
                .map(|thumbnail| thumbnail.image)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::assert_matches;

    #[test]
    fn removed_files_are_no_longer_listed() {
        let mut catalog = Catalog::demo();

        assert!(catalog.remove("benchy.gcode"));
        assert!(!catalog.remove("benchy.gcode"));
        assert!(catalog.find("benchy.gcode").is_none());
    }

    #[test]
    fn a_rewritten_file_keeps_its_name_and_has_another_size_and_time() {
        let mut catalog = Catalog::demo();
        let before = catalog.find("unread.gcode").unwrap().list_entry();

        catalog.rewrite("unread.gcode", "calibration_cube.gcode").unwrap();

        let metadata = catalog.find("unread.gcode").unwrap().metadata().expect("read by now");
        let cube = catalog.find("calibration_cube.gcode").unwrap().metadata().unwrap();
        assert_eq!(metadata["filename"], "unread.gcode");
        assert_eq!((&metadata["size"], &metadata["slicer"]), (&cube["size"], &cube["slicer"]));
        assert_ne!(metadata["size"], before["size"]);
        assert!(metadata["modified"].as_f64() > before["modified"].as_f64());
        assert!(catalog.rewrite("missing.gcode", "benchy.gcode").is_none());
    }

    #[test]
    fn finds_files_by_path() {
        let catalog = Catalog::demo();

        assert!(catalog.find("benchy.gcode").is_some());
        assert!(catalog.find("missing.gcode").is_none());
    }

    #[test]
    fn metadata_points_to_servable_thumbnails() {
        let catalog = Catalog::demo();
        let thumbnail_of = |file: &str, index: usize| {
            let metadata = catalog.find(file).unwrap().metadata().unwrap();
            catalog.thumbnail(metadata["thumbnails"][index]["relative_path"].as_str().unwrap())
        };

        assert_matches!(
            thumbnail_of("benchy.gcode", 1),
            Some(ThumbnailImage::Png(png)) if png.starts_with(b"\x89PNG")
        );
        assert_matches!(thumbnail_of("long_job.gcode", 0), Some(ThumbnailImage::Svg(_)));
        assert_eq!(catalog.find("calibration_cube.gcode").unwrap().metadata().unwrap()["thumbnails"], json!([]));
    }

    #[test]
    fn a_file_without_metadata_has_neither_metadata_nor_thumbnails() {
        let catalog = Catalog::demo();
        let file = catalog.find("unread.gcode").unwrap();

        assert_eq!(file.metadata(), None);
        assert_eq!(file.thumbnails(), json!([]));
        assert!(catalog.list().as_array().unwrap().iter().any(|entry| entry["path"] == "unread.gcode"));
    }

    #[test]
    fn history_lists_completed_jobs_after_the_newest_cancelled_and_a_failed_one() {
        let history = Catalog::demo().history();

        assert_eq!(history["count"], 4);
        assert_eq!(history["jobs"][0]["status"], "cancelled");
        assert_eq!(history["jobs"][1]["status"], "klippy_shutdown");
        assert_eq!(history["jobs"][2]["status"], "completed");
    }

    #[test]
    fn list_contains_all_files_with_moonraker_fields() {
        let list = Catalog::demo().list();

        assert_eq!(list.as_array().unwrap().len(), 4);
        assert_eq!(list[0]["permissions"], "rw");
    }
}
