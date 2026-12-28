//! The file list: the files of the printer with their facts and thumbnails, and the files marked in the list.

use crate::items::{bar_colors, replace_rows};
use crate::view::FileMaterial;
use crate::{FileEvent, FileItem, FileMaterialItem, Printer, format, view};
use chrono::Local;
use sailhand_core::domain::file_catalog::FileCatalog;
use sailhand_core::domain::print_picture::AheadFile;
use sailhand_core::domain::spools::FilamentColors;
use sailhand_core::sources::moonraker_server::files::FileEntry;
use sailhand_core::sources::moonraker_server::history::JobOutcome;
use slint::{Image, Model, ModelRc, SharedString, VecModel};
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;

/// The picture of a file, for the lists and until the print page has one of its own.
#[derive(Clone)]
pub struct FilePicture {
    pub image: Image,
    /// Drawn from the G-code, not the slicer's: it may be cropped to the shape of its place.
    pub is_own: bool,
}

/// What is known about the files of the printer.
#[derive(Default)]
pub struct FileState {
    pub catalog: FileCatalog,
    pub thumbnails: HashMap<String, FilePicture>,
    /// Paths of the files marked in the list; they outlive a rebuild of the rows.
    marked: BTreeSet<String>,
}

impl FileState {
    /// Marks or unmarks a file; marked files can be deleted, a single one can be prepared.
    pub fn toggle_mark(&mut self, path: &str) {
        if !self.marked.remove(path) {
            self.marked.insert(path.to_owned());
        }
    }

    pub fn clear_marks(&mut self) {
        self.marked.clear();
    }

    /// The marked files, which are no longer marked afterwards.
    pub fn take_marked(&mut self) -> Vec<String> {
        std::mem::take(&mut self.marked).into_iter().collect()
    }

    /// Files that vanished from the list are no longer marked.
    pub fn forget_vanished_marks(&mut self, files: &[FileEntry]) {
        let listed: BTreeSet<&str> = files.iter().map(|file| file.path.as_str()).collect();
        self.marked.retain(|path| listed.contains(path.as_str()));
    }

    /// The files on the print page without a job, for pictures of their own. Those without metadata cannot be drawn yet.
    /// None on Android: there each file would come over Wi-Fi, unasked and up to some hundred MB large.
    pub fn wanted_pictures(&self) -> Vec<AheadFile> {
        if cfg!(target_os = "android") {
            return Vec::new();
        }
        let recent = self.catalog.entries().iter().take(RECENT_FILES);
        recent
            .filter(|file| self.catalog.metadata(&file.path).is_some())
            .map(|file| AheadFile { filename: file.path.clone(), modified: file.modified })
            .collect()
    }

    /// The row of a file.
    pub fn row(&self, file: &FileEntry) -> FileItem {
        let info = self.catalog.info(file);
        let facts = view::file_facts(&info);
        let thumbnail = self.thumbnails.get(&file.path);
        FileItem {
            path: file.path.as_str().into(),
            name: format::job_name(&file.path).into(),
            date: facts.date.into(),
            short_date: format::unix_short_date(Local::now(), info.date).into(),
            event: file_event(facts.last_outcome),
            material: facts
                .materials
                .iter()
                .map(|material| material.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
                .into(),
            materials: material_model(&facts.materials),
            weight: facts.weight.into(),
            nozzle: facts.nozzle.into(),
            time: facts.time.into(),
            extruder_temperature: facts.extruder_temperature.into(),
            bed_temperature: facts.bed_temperature.into(),
            chamber_temperature: facts.chamber_temperature.into(),
            thumbnail: thumbnail.map(|picture| picture.image.clone()).unwrap_or_default(),
            has_thumbnail: thumbnail.is_some(),
            thumbnail_is_own: thumbnail.is_some_and(|picture| picture.is_own),
            marked: self.marked.contains(&file.path),
        }
    }
}

/// The default model for no materials, so that two rows without any compare equal.
fn material_model(materials: &[FileMaterial]) -> ModelRc<FileMaterialItem> {
    if materials.is_empty() {
        return ModelRc::default();
    }
    let item = |material: &FileMaterial| FileMaterialItem {
        name: material.name.as_str().into(),
        colors: bar_colors(&FilamentColors { colors: material.color.into_iter().collect(), longitudinal: false }),
    };
    ModelRc::new(VecModel::from(materials.iter().map(item).collect::<Vec<_>>()))
}

/// `row` with the materials model of the row `shown` in its place while the materials are the same: a new model counts
/// as a change of the row.
fn keeping_materials(mut row: FileItem, shown: Option<&FileItem>) -> FileItem {
    if let Some(shown) = shown.filter(|shown| shown.materials.iter().eq(row.materials.iter())) {
        row.materials = shown.materials.clone();
    }
    row
}

/// What the date of a row tells: the upload, or how the newest print ended.
fn file_event(outcome: Option<JobOutcome>) -> FileEvent {
    match outcome {
        None => FileEvent::Uploaded,
        Some(JobOutcome::Completed) => FileEvent::Completed,
        Some(JobOutcome::Cancelled) => FileEvent::Cancelled,
        Some(JobOutcome::Failed) => FileEvent::Failed,
    }
}

/// How many of the newest files the print page offers while there is no job.
const RECENT_FILES: usize = 4;

#[derive(Default)]
pub struct FilesView {
    rows: Rc<VecModel<FileItem>>,
    /// The newest files (the list is sorted newest first), for the print page without a job.
    recent: Rc<VecModel<FileItem>>,
    marked_names: Rc<VecModel<SharedString>>,
}

impl FilesView {
    pub fn bind(&self, printer: &Printer) {
        printer.set_marked_file_names(ModelRc::from(self.marked_names.clone()));
        printer.set_files(ModelRc::from(self.rows.clone()));
        printer.set_recent_files(ModelRc::from(self.recent.clone()));
    }

    pub fn show_rows(&self, state: &FileState) {
        let entries = state.catalog.entries().iter().enumerate();
        let rows: Vec<FileItem> = entries
            .map(|(index, entry)| keeping_materials(state.row(entry), self.rows.row_data(index).as_ref()))
            .collect();
        replace_rows(&self.recent, rows.iter().take(RECENT_FILES).cloned().collect());
        replace_rows(&self.rows, rows);
    }

    /// Brings one row up to date, e.g. after its thumbnail arrived.
    pub fn update_row(&self, state: &FileState, filename: &str) {
        let Some(index) = state.catalog.position(filename) else { return };
        let row = keeping_materials(state.row(&state.catalog.entries()[index]), self.rows.row_data(index).as_ref());
        if index < self.recent.row_count() {
            self.recent.set_row_data(index, row.clone());
        }
        if index < self.rows.row_count() {
            self.rows.set_row_data(index, row);
        }
    }

    /// How many files are marked with their names, and which one if it is a single one (the one to prepare).
    pub fn show_marks(&self, printer: &Printer, state: &FileState) {
        printer.set_marked_file_count(i32::try_from(state.marked.len()).unwrap_or(i32::MAX));
        let single = match state.marked.iter().collect::<Vec<_>>().as_slice() {
            [path] => Some((*path).clone()),
            _ => None,
        };
        printer.set_marked_file_path(single.as_deref().unwrap_or_default().into());
        printer.set_marked_file_name(single.as_deref().map_or_default(format::job_name).into());
        replace_rows(&self.marked_names, state.marked.iter().map(|path| format::job_name(path).into()).collect());
    }
}
