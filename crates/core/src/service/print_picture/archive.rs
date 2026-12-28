//! The drawings kept on this machine: one folder per printer, two files per G-code file. Their names come from what the
//! file list says about the file, so the list alone tells which of them are out of date.
//!
//! No lock is held while the disk works: the thread that draws has the lowest priority, and others would wait for it.

use crate::atomic_file::write_atomically;
use crate::domain::print_picture::{FileFacts, KEPT_FORMAT, Keepsake, portrait_image};
use crate::moonraker::Endpoint;
use crate::settings::SavedPrinter;
use crate::sources::moonraker_server::files::{FileEntry, ThumbnailImage};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

/// Bytes of the SHA-256 in a name; more than enough to tell files apart.
const NAME_BYTES: usize = 16;
const TEMPORARY: &str = "tmp";
/// A use is noted at most this often; every note is a write to an SD card.
const USE_NOTED_EVERY: Duration = Duration::from_hours(24);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Drawing,
    Portrait,
}

impl Kind {
    const ALL: [Self; 2] = [Self::Drawing, Self::Portrait];

    fn extension(self) -> &'static str {
        match self {
            Self::Drawing => "drawing",
            Self::Portrait => "portrait",
        }
    }
}

/// The archive of all printers; cheap to clone.
#[derive(Debug, Clone)]
pub struct PictureArchive {
    shared: Arc<Shared>,
}

#[derive(Debug)]
struct Shared {
    root: PathBuf,
    /// For all printers together, in bytes; 0 keeps nothing.
    limit: u64,
    /// What the folder of each saved printer is named after, by the address of the printer.
    printers: Mutex<HashMap<String, String>>,
    /// The lists show the portraits.
    are_portraits_shown: AtomicBool,
}

impl PictureArchive {
    /// Touches nothing yet, see [`tidy`](Self::tidy).
    pub fn new(root: PathBuf, limit: u64, printers: &[SavedPrinter]) -> Self {
        let shared = Shared {
            root,
            limit,
            printers: Mutex::new(identities(printers)),
            are_portraits_shown: AtomicBool::new(true),
        };
        Self { shared: Arc::new(shared) }
    }

    /// The saved printers from now on; call it before a connection to one of them. Returns the folders of those that are
    /// no longer among them, see [`clear`].
    pub(in crate::service) fn know_printers(&self, printers: &[SavedPrinter]) -> Vec<PathBuf> {
        let mut known = lock(&self.shared.printers);
        let before = std::mem::replace(&mut *known, identities(printers));
        let gone = before.into_values().filter(|identity| !known.values().any(|kept| kept == identity));
        gone.map(|identity| self.folder(&identity)).collect()
    }

    pub(in crate::service) fn show_portraits(&self, are_shown: bool) {
        self.shared.are_portraits_shown.store(are_shown, Ordering::Relaxed);
    }

    pub(in crate::service) fn keeps_something(&self) -> bool {
        self.shared.limit > 0
    }

    /// For the start of the program, before anything is written: removes what an interrupted write left behind and what
    /// a smaller limit no longer allows.
    pub(in crate::service) fn tidy(&self) {
        for folder in subfolders(&self.shared.root) {
            files_in(&folder)
                .filter(|path| path.extension().is_some_and(|extension| extension == TEMPORARY))
                .for_each(|path| remove(&path));
        }
        self.trim();
        for folder in subfolders(&self.shared.root) {
            // Fails for one that is not empty.
            let _ = fs::remove_dir(folder);
        }
    }

    pub(in crate::service) fn of_printer(&self, endpoint: &Endpoint) -> PrinterArchive {
        let address = endpoint.display();
        let identity = lock(&self.shared.printers).get(&address).cloned().unwrap_or(address);
        PrinterArchive { folder: self.folder(&identity), archive: self.clone(), listed: Arc::default() }
    }

    fn folder(&self, identity: &str) -> PathBuf {
        self.shared.root.join(short_digest(identity))
    }

    /// Removes the longest unused files until the rest is within the limit.
    fn trim(&self) {
        let mut entries: Vec<Entry> =
            subfolders(&self.shared.root).iter().flat_map(|folder| entries_of(folder)).collect();
        let mut total: u64 = entries.iter().map(|entry| entry.bytes).sum();
        entries.sort_by_key(|entry| entry.used);
        for entry in entries {
            if total <= self.shared.limit {
                break;
            }
            remove(&entry.path);
            total -= entry.bytes;
        }
    }
}

/// The `uuid` stays when a printer gets another address.
fn identities(printers: &[SavedPrinter]) -> HashMap<String, String> {
    let identity = |printer: &SavedPrinter| printer.uuid.clone().unwrap_or_else(|| printer.address.clone());
    printers.iter().map(|printer| (printer.address.clone(), identity(printer))).collect()
}

/// Removes a folder of the archive with what is ours in it.
pub(in crate::service) fn clear(folder: &Path) {
    entries_of(folder).iter().for_each(|entry| remove(&entry.path));
    // Fails for one that is not empty.
    let _ = fs::remove_dir(folder);
}

/// The part of the archive that belongs to one printer; cheap to clone.
#[derive(Debug, Clone)]
pub(in crate::service) struct PrinterArchive {
    folder: PathBuf,
    archive: PictureArchive,
    /// The names of all files in the printer's last list; `None` before the first one.
    listed: Arc<Mutex<Option<HashSet<String>>>>,
}

impl PrinterArchive {
    /// The [`Keepsake::drawing`] kept of exactly this version of the file.
    pub(super) fn drawing(&self, facts: &FileFacts) -> Option<Vec<u8>> {
        self.read(facts, Kind::Drawing)
    }

    pub(super) fn discard_drawing(&self, facts: &FileFacts) {
        remove(&self.path(facts, Kind::Drawing));
    }

    /// `None` too while the lists show the slicer's pictures.
    pub(in crate::service) fn portrait(&self, facts: &FileFacts) -> Option<ThumbnailImage> {
        if !self.archive.shared.are_portraits_shown.load(Ordering::Relaxed) {
            return None;
        }
        let bytes = self.read(facts, Kind::Portrait)?;
        let Some(image) = portrait_image(&bytes, facts) else {
            remove(&self.path(facts, Kind::Portrait));
            return None;
        };
        Some(ThumbnailImage::Rgba { width: image.width, height: image.height, pixels: image.pixels })
    }

    /// Does nothing for a file that is gone or has changed meanwhile.
    pub(super) fn keep(&self, keepsake: &Keepsake) {
        let facts = &keepsake.facts;
        if !self.is_listed(facts) {
            return;
        }
        let portrait = keepsake.portrait.as_ref().map(|portrait| (Kind::Portrait, &portrait.bytes));
        for (kind, bytes) in [(Kind::Drawing, &keepsake.drawing)].into_iter().chain(portrait) {
            if let Err(error) = write_atomically(&self.path(facts, kind), bytes, false) {
                log::warn!("cannot keep the print picture: {error}");
                break;
            }
        }
        // A list that came while the files were written did not find them yet.
        if !self.is_listed(facts) {
            Kind::ALL.iter().for_each(|kind| remove(&self.path(facts, *kind)));
        }
        self.archive.trim();
    }

    /// Removes what is kept of files that are no longer there or have changed. An empty list says nothing: a USB stick or
    /// share that is not mounted yet looks the same.
    pub(in crate::service) fn reconcile(&self, files: &[FileEntry]) {
        if files.is_empty() {
            return;
        }
        let names: HashSet<String> = files.iter().map(|file| name_of(&file.path, file.size, file.modified)).collect();
        // First the list, then the files, see `keep`.
        *lock(&self.listed) = Some(names.clone());
        for Entry { path, .. } in entries_of(&self.folder) {
            if !path.file_stem().and_then(|name| name.to_str()).is_some_and(|name| names.contains(name)) {
                remove(&path);
            }
        }
    }

    fn is_listed(&self, facts: &FileFacts) -> bool {
        lock(&self.listed).as_ref().is_none_or(|names| names.contains(&name_of_facts(facts)))
    }

    fn read(&self, facts: &FileFacts, kind: Kind) -> Option<Vec<u8>> {
        let path = self.path(facts, kind);
        match fs::read(&path) {
            Ok(bytes) => {
                note_use(&path);
                Some(bytes)
            }
            Err(error) => {
                if error.kind() != io::ErrorKind::NotFound {
                    log::warn!("cannot read a kept print picture: {error}");
                    remove(&path);
                }
                None
            }
        }
    }

    fn path(&self, facts: &FileFacts, kind: Kind) -> PathBuf {
        self.folder.join(name_of_facts(facts)).with_extension(kind.extension())
    }
}

fn name_of_facts(facts: &FileFacts) -> String {
    name_of(&facts.filename, facts.size, facts.modified)
}

/// Moonraker reports the same size and time in the file list and in the metadata.
fn name_of(path: &str, size: u64, modified: f64) -> String {
    let milliseconds = (modified * 1000.0).round() as i64;
    short_digest(&format!("{KEPT_FORMAT}\n{size}\n{milliseconds}\n{path}"))
}

fn short_digest(text: &str) -> String {
    let digest = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, text.as_bytes());
    digest.as_ref()[..NAME_BYTES].iter().map(|byte| format!("{byte:02x}")).collect()
}

struct Entry {
    path: PathBuf,
    bytes: u64,
    used: SystemTime,
}

/// Only files of the archive; anything else in the folder is not ours.
fn entries_of(folder: &Path) -> Vec<Entry> {
    let is_ours = |path: &PathBuf| {
        let extension = path.extension().and_then(|extension| extension.to_str());
        Kind::ALL.iter().any(|kind| extension == Some(kind.extension()))
    };
    let entry = |path: PathBuf| {
        let metadata = fs::metadata(&path).ok()?;
        Some(Entry { bytes: metadata.len(), used: metadata.modified().ok()?, path })
    };
    files_in(folder).filter(is_ours).filter_map(entry).collect()
}

fn files_in(folder: &Path) -> impl Iterator<Item = PathBuf> + use<> {
    children(folder).filter(|path| path.is_file())
}

fn subfolders(folder: &Path) -> Vec<PathBuf> {
    children(folder).filter(|path| path.is_dir()).collect()
}

/// Nothing for a folder that is not there.
fn children(folder: &Path) -> impl Iterator<Item = PathBuf> + use<> {
    fs::read_dir(folder).into_iter().flatten().filter_map(|child| Some(child.ok()?.path()))
}

fn remove(path: &Path) {
    if let Err(error) = fs::remove_file(path)
        && error.kind() != io::ErrorKind::NotFound
    {
        log::warn!("cannot remove a kept print picture: {error}");
    }
}

/// The time of the file is that of its last use.
fn note_use(path: &Path) {
    let noted = fs::metadata(path).and_then(|metadata| metadata.modified());
    let is_recent = noted.is_ok_and(|noted| noted.elapsed().is_ok_and(|since| since < USE_NOTED_EVERY));
    if !is_recent && let Ok(file) = File::options().write(true).open(path) {
        // Without it the file only goes earlier.
        let _ = file.set_modified(SystemTime::now());
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::print_picture::{PictureImage, Portrait};
    use crate::sources::gcode_file::Dialect;
    use tempfile::TempDir;

    const NO_LIMIT: u64 = u64::MAX;
    const DAY: Duration = Duration::from_hours(24);

    fn facts(filename: &str) -> FileFacts {
        FileFacts {
            filename: filename.into(),
            size: 1000,
            modified: 1_700_000_000.123_456,
            dialect: Dialect::Generic,
            height: None,
            layer_height: None,
            filament_diameter: 1.75,
            filament_colors: Vec::new(),
        }
    }

    fn listed(filename: &str) -> FileEntry {
        let FileFacts { filename, size, modified, .. } = facts(filename);
        FileEntry { path: filename, modified, size }
    }

    /// 100 bytes each for drawing and portrait.
    fn keepsake(filename: &str) -> Keepsake {
        let image = PictureImage { width: 1, height: 1, pixels: vec![0; 4] };
        Keepsake {
            facts: facts(filename),
            drawing: vec![1; 100],
            portrait: Some(Portrait { bytes: vec![2; 100], image }),
        }
    }

    fn archive(root: &TempDir, limit: u64) -> PictureArchive {
        PictureArchive::new(root.path().join("pictures"), limit, &[])
    }

    fn printer(archive: &PictureArchive, address: &str) -> PrinterArchive {
        archive.of_printer(&Endpoint::parse(address).unwrap())
    }

    fn saved(address: &str, uuid: Option<&str>) -> SavedPrinter {
        let address = Endpoint::parse(address).unwrap().display();
        SavedPrinter { address, uuid: uuid.map(str::to_owned), ..SavedPrinter::default() }
    }

    fn age(printer: &PrinterArchive, filename: &str, days: u32) {
        for kind in Kind::ALL {
            let file = File::options().write(true).open(printer.path(&facts(filename), kind)).unwrap();
            file.set_modified(SystemTime::now() - DAY * days).unwrap();
        }
    }

    fn has(printer: &PrinterArchive, filename: &str) -> bool {
        printer.path(&facts(filename), Kind::Drawing).exists()
    }

    #[test]
    fn only_the_same_version_of_a_file_is_found() {
        let root = TempDir::new().unwrap();
        let printer = printer(&archive(&root, NO_LIMIT), "voron");
        printer.keep(&keepsake("a.gcode"));

        assert_eq!(printer.drawing(&facts("a.gcode")), Some(vec![1; 100]));
        assert_eq!(printer.drawing(&facts("b.gcode")), None);
        assert_eq!(printer.drawing(&FileFacts { modified: 1_700_000_001.0, ..facts("a.gcode") }), None);
        assert_eq!(printer.drawing(&FileFacts { size: 1001, ..facts("a.gcode") }), None);
    }

    #[test]
    fn a_portrait_nobody_can_read_is_removed() {
        let root = TempDir::new().unwrap();
        let printer = printer(&archive(&root, NO_LIMIT), "voron");
        printer.keep(&keepsake("a.gcode"));

        assert_eq!(printer.portrait(&facts("a.gcode")), None);
        assert!(!printer.path(&facts("a.gcode"), Kind::Portrait).exists());
        assert!(has(&printer, "a.gcode"));
    }

    #[test]
    fn what_the_list_no_longer_has_goes() {
        let root = TempDir::new().unwrap();
        let printer = printer(&archive(&root, NO_LIMIT), "voron");
        for name in ["same", "deleted", "resliced", "resized"] {
            printer.keep(&keepsake(name));
        }
        printer.reconcile(&[
            listed("same"),
            FileEntry { modified: 1_800_000_000.0, ..listed("resliced") },
            FileEntry { size: 5, ..listed("resized") },
        ]);

        assert!(has(&printer, "same"));
        assert_eq!(files_in(&printer.folder).count(), 2);
    }

    #[test]
    fn an_empty_list_removes_nothing() {
        let root = TempDir::new().unwrap();
        let printer = printer(&archive(&root, NO_LIMIT), "voron");
        printer.keep(&keepsake("a"));
        printer.reconcile(&[]);
        assert!(has(&printer, "a"));
    }

    #[test]
    fn a_drawing_of_a_file_that_is_gone_meanwhile_is_not_kept() {
        let root = TempDir::new().unwrap();
        let printer = printer(&archive(&root, NO_LIMIT), "voron");
        printer.reconcile(&[listed("other")]);
        printer.keep(&keepsake("a"));
        assert!(!has(&printer, "a"));
        printer.keep(&keepsake("other"));
        assert!(has(&printer, "other"));
    }

    #[test]
    fn the_list_of_one_printer_says_nothing_about_another() {
        let root = TempDir::new().unwrap();
        let archive = archive(&root, NO_LIMIT);
        let [voron, sidewinder] = ["voron", "sidewinder"].map(|address| printer(&archive, address));
        voron.keep(&keepsake("a"));
        sidewinder.keep(&keepsake("a"));
        voron.reconcile(&[listed("b")]);
        assert!(!has(&voron, "a"));
        assert!(has(&sidewinder, "a"));
    }

    #[test]
    fn beyond_the_limit_the_longest_unused_goes_whichever_printer_it_is_of() {
        let root = TempDir::new().unwrap();
        let archive = archive(&root, 600);
        let [voron, sidewinder] = ["voron", "sidewinder"].map(|address| printer(&archive, address));
        voron.keep(&keepsake("used"));
        voron.keep(&keepsake("newer"));
        sidewinder.keep(&keepsake("oldest"));
        age(&voron, "used", 9);
        age(&voron, "newer", 3);
        age(&sidewinder, "oldest", 5);
        assert!(voron.drawing(&facts("used")).is_some());
        // Its portrait was not looked at.
        voron.keep(&keepsake("last"));

        assert!(has(&voron, "used") && has(&voron, "newer") && has(&voron, "last"));
        assert!(!voron.path(&facts("used"), Kind::Portrait).exists());
        assert_eq!(entries_of(&sidewinder.folder).len(), 1);
    }

    #[test]
    fn a_smaller_limit_counts_from_the_start_and_none_empties_the_archive() {
        let root = TempDir::new().unwrap();
        let first = printer(&archive(&root, NO_LIMIT), "voron");
        for (name, days) in [("a", 3), ("b", 2), ("c", 1)] {
            first.keep(&keepsake(name));
            age(&first, name, days);
        }
        archive(&root, 200).tidy();
        assert!(!has(&first, "a") && !has(&first, "b") && has(&first, "c"));

        let foreign = root.path().join("pictures").join("notes.txt");
        fs::write(&foreign, "mine").unwrap();
        archive(&root, 0).tidy();
        assert!(!first.folder.exists());
        assert!(foreign.exists());
    }

    #[test]
    fn what_an_interrupted_write_left_goes_at_the_start() {
        let root = TempDir::new().unwrap();
        let archive = archive(&root, NO_LIMIT);
        let printer = printer(&archive, "voron");
        printer.keep(&keepsake("a"));
        let leftover = printer.folder.join("b.drawing.tmp");
        fs::write(&leftover, "half").unwrap();
        archive.tidy();
        assert!(!leftover.exists() && has(&printer, "a"));
    }

    #[test]
    fn a_folder_that_cannot_be_written_is_no_fault() {
        let root = TempDir::new().unwrap();
        fs::write(root.path().join("pictures"), "a file, not a folder").unwrap();
        let printer = printer(&archive(&root, NO_LIMIT), "voron");
        printer.keep(&keepsake("a"));
        assert_eq!(printer.drawing(&facts("a")), None);
    }

    #[test]
    fn a_printer_with_a_uuid_keeps_its_folder_under_another_address() {
        let root = TempDir::new().unwrap();
        let archive = archive(&root, NO_LIMIT);
        archive.know_printers(&[saved("voron", Some("29f7"))]);
        printer(&archive, "voron").keep(&keepsake("a"));

        assert_eq!(archive.know_printers(&[saved("192.0.2.7", Some("29f7"))]), Vec::<PathBuf>::new());
        assert!(has(&printer(&archive, "192.0.2.7"), "a"));
    }

    #[test]
    fn a_printer_no_longer_saved_takes_its_folder_with_it() {
        let root = TempDir::new().unwrap();
        let archive = archive(&root, NO_LIMIT);
        archive.know_printers(&[saved("voron", Some("29f7")), saved("sidewinder", None)]);
        let [voron, sidewinder] = ["voron", "sidewinder"].map(|address| printer(&archive, address));
        voron.keep(&keepsake("a"));
        sidewinder.keep(&keepsake("a"));

        let gone = archive.know_printers(&[saved("voron", Some("29f7"))]);
        gone.iter().for_each(|folder| clear(folder));

        assert!(!sidewinder.folder.exists());
        assert!(has(&voron, "a"));
    }
}
