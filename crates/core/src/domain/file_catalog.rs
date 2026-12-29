//! The file list with what is known about each file from three sources: its metadata (Moonraker's file manager), its
//! last completed and last ended print (Moonraker's job history) and the spool that print used (Spoolman).
//!
//! The history names a job by its file name only. A file changed after a job started (sliced again, uploaded under the
//! same name) is another file, so that job and older ones say nothing about it.

use crate::sources::moonraker_server::files::{FileEntry, FileMetadata};
use crate::sources::moonraker_server::history::{EndedJob, JobOutcome, LastPrint, PrintHistory};
use crate::sources::spoolman::Spool;
use std::collections::{HashMap, HashSet};

/// This many files of the list get their metadata and thumbnail right away; the rest stays plain.
const DETAILS_LIMIT: usize = 40;

/// Everything known about one file of the list.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FileInfo<'a> {
    pub entry: &'a FileEntry,
    pub metadata: Option<&'a FileMetadata>,
    pub last_print: Option<&'a LastPrint>,
    /// How the newest ended print of the file went; `None` if none is known.
    pub last_outcome: Option<JobOutcome>,
    /// When that print ended, else when the file was uploaded (Unix seconds).
    pub date: f64,
    /// The one spool the last print used, if Spoolman is known to have it.
    pub spool: Option<&'a Spool>,
}

/// The file list together with what arrives later for its files: metadata, the last completed prints and their
/// spools. The data comes from separate queries; this joins them and decides which files still need details.
#[derive(Debug, Clone, Default)]
pub struct FileCatalog {
    entries: Vec<FileEntry>,
    metadata: HashMap<String, FileMetadata>,
    last_prints: HashMap<String, LastPrint>,
    /// When each file was last started (Unix seconds); with the upload time it orders the list.
    last_started: HashMap<String, f64>,
    last_ended: HashMap<String, EndedJob>,
    /// Files whose details were asked for since the last file list.
    requested: HashSet<String>,
    spools: HashMap<u32, Spool>,
}

impl FileCatalog {
    /// Takes a new file list. A file that was changed since the last list loses its metadata, so it is loaded again;
    /// a file that left the list loses it too, except `in_use`, the file of the shown job, whose details the print
    /// page still needs. Both kinds are returned, because whatever else was kept for them (thumbnails) is outdated.
    pub fn set_entries(&mut self, entries: Vec<FileEntry>, in_use: &str) -> Vec<String> {
        let now: HashMap<&str, f64> = entries.iter().map(|entry| (entry.path.as_str(), entry.modified)).collect();
        let outdated: Vec<String> = self
            .entries
            .iter()
            .filter(|entry| match now.get(entry.path.as_str()) {
                Some(modified) => *modified != entry.modified,
                None => entry.path != in_use,
            })
            .map(|entry| entry.path.clone())
            .collect();
        for path in &outdated {
            self.metadata.remove(path);
        }
        self.entries = entries;
        // A new list asks again for what is still missing, also after a query that failed: Moonraker reports the end of
        // a metadata scan only with a new list (`file_manager.py`, `_notify_root_updated`).
        self.requested.clear();
        self.sort();
        outdated
    }

    /// Newest first: a file counts as new when it was uploaded, last started or last ended, whichever came last, so a
    /// file printed again is found at the top.
    fn sort(&mut self) {
        let mut entries = std::mem::take(&mut self.entries);
        entries.sort_by(|left, right| {
            self.latest(right).total_cmp(&self.latest(left)).then_with(|| left.path.cmp(&right.path))
        });
        self.entries = entries;
    }

    /// When the file was uploaded, last started or last ended, whichever is latest.
    fn latest(&self, entry: &FileEntry) -> f64 {
        let started = self.last_started.get(&entry.path).copied().unwrap_or(f64::MIN);
        self.date(entry).max(started)
    }

    /// When the newest ended print of the file ended, else when the file was uploaded.
    fn date(&self, entry: &FileEntry) -> f64 {
        self.last_ended(entry).map_or(entry.modified, |job| job.end_time)
    }

    fn last_ended(&self, entry: &FileEntry) -> Option<&EndedJob> {
        self.last_ended.get(&entry.path).filter(|job| is_of_version(job.start_time, Some(entry.modified)))
    }

    /// When the file was last changed, as far as the list or its metadata tell.
    fn modified(&self, path: &str) -> Option<f64> {
        let listed = self.entries.iter().find(|entry| entry.path == path).map(|entry| entry.modified);
        listed.or_else(|| self.metadata(path).map(|metadata| metadata.modified))
    }

    pub fn entries(&self) -> &[FileEntry] {
        &self.entries
    }

    /// Files at the top of the list whose metadata or thumbnail is neither there nor asked for yet; they count as asked
    /// for now. `has_picture` tells for which files one arrived: over a bad line it may be missing.
    pub fn take_needing_details(&mut self, has_picture: impl Fn(&str) -> bool) -> Vec<String> {
        let is_complete = |path: &str| {
            let metadata = self.metadata.get(path);
            metadata.is_some_and(|metadata| has_picture(path) || metadata.thumbnail_path().is_none())
        };
        let needed: Vec<String> = self
            .entries
            .iter()
            .take(DETAILS_LIMIT)
            .filter(|entry| !is_complete(&entry.path) && !self.requested.contains(&entry.path))
            .map(|entry| entry.path.clone())
            .collect();
        self.requested.extend(needed.iter().cloned());
        needed
    }

    /// The files whose details are known, also of one that is not in the list.
    pub fn with_details(&self) -> Vec<String> {
        self.metadata.keys().cloned().collect()
    }

    /// Metadata also arrives for the file of the running job, which need not be in the list.
    pub fn store_metadata(&mut self, metadata: FileMetadata) {
        self.metadata.insert(metadata.filename.clone(), metadata);
    }

    /// Takes what the job history tells about the files; a file printed recently moves up.
    pub fn store_history(&mut self, history: PrintHistory) {
        self.last_prints = history.last_prints;
        self.last_started = history.last_started;
        self.last_ended = history.last_ended;
        self.sort();
    }

    /// Spools of Spoolman that last prints may have used; a spool that is known stays until it is replaced.
    pub fn store_spools(&mut self, spools: impl IntoIterator<Item = Spool>) {
        self.spools.extend(spools.into_iter().map(|spool| (spool.id, spool)));
    }

    pub fn metadata(&self, path: &str) -> Option<&FileMetadata> {
        self.metadata.get(path)
    }

    /// The last completed print of the file as it is now.
    pub fn last_print(&self, path: &str) -> Option<&LastPrint> {
        self.last_print_of(path, self.modified(path))
    }

    fn last_print_of(&self, path: &str, modified: Option<f64>) -> Option<&LastPrint> {
        self.last_prints.get(path).filter(|last_print| is_of_version(last_print.start_time, modified))
    }

    pub fn spool(&self, id: u32) -> Option<&Spool> {
        self.spools.get(&id)
    }

    pub fn position(&self, path: &str) -> Option<usize> {
        self.entries.iter().position(|entry| entry.path == path)
    }

    pub fn info<'a>(&'a self, entry: &'a FileEntry) -> FileInfo<'a> {
        let last_print = self.last_print_of(&entry.path, Some(entry.modified));
        let spool = last_print
            .filter(|last_print| last_print.spool_ids.len() == 1)
            .and_then(|last_print| self.spools.get(&last_print.spool_ids[0]));
        FileInfo {
            entry,
            metadata: self.metadata(&entry.path),
            last_print,
            last_outcome: self.last_ended(entry).map(|job| job.outcome),
            date: self.date(entry),
            spool,
        }
    }
}

/// Whether a job that started at `start_time` printed the file as it is now; without a known change time it did.
fn is_of_version(start_time: f64, modified: Option<f64>) -> bool {
    modified.is_none_or(|modified| start_time >= modified)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sources::moonraker_server::files::Thumbnail;

    fn entry(path: &str) -> FileEntry {
        FileEntry { path: path.to_owned(), modified: 1.0, size: 10 }
    }

    fn metadata(path: &str) -> FileMetadata {
        FileMetadata { filename: path.to_owned(), estimated_time: Some(60.0), ..FileMetadata::default() }
    }

    fn last_prints<const N: usize>(prints: [(&str, LastPrint); N]) -> PrintHistory {
        let last_prints = prints.into_iter().map(|(path, print)| (path.to_owned(), print)).collect();
        PrintHistory { last_prints, ..PrintHistory::default() }
    }

    fn ended(start_time: f64, end_time: f64, outcome: JobOutcome) -> EndedJob {
        EndedJob { start_time, end_time, outcome }
    }

    #[test]
    fn the_catalog_joins_entry_metadata_and_last_print_of_a_file() {
        let mut catalog = FileCatalog::default();
        catalog.set_entries(vec![entry("a.gcode"), entry("b.gcode")], "");
        catalog.store_metadata(metadata("a.gcode"));
        let last_print = LastPrint { start_time: 2.0, print_duration: 5.0, filament_used: 1.0, ..LastPrint::default() };
        catalog.store_history(last_prints([("a.gcode", last_print)]));

        let a = catalog.info(&catalog.entries()[0]);
        let b = catalog.info(&catalog.entries()[1]);

        assert_eq!((a.metadata.is_some(), a.last_print.is_some()), (true, true));
        assert_eq!((b.metadata.is_some(), b.last_print.is_some()), (false, false));
        assert_eq!(catalog.position("b.gcode"), Some(1));
        assert_eq!(catalog.position("c.gcode"), None);
    }

    #[test]
    fn only_files_without_metadata_at_the_top_of_the_list_need_details() {
        let mut catalog = FileCatalog::default();
        let names: Vec<String> = (0..DETAILS_LIMIT + 5).map(|index| format!("f{index}.gcode")).collect();
        let newest_first =
            names.iter().enumerate().map(|(index, name)| FileEntry { modified: -(index as f64), ..entry(name) });
        catalog.set_entries(newest_first.collect(), "");
        catalog.store_metadata(metadata("f0.gcode"));

        let needing = catalog.take_needing_details(|_| false);

        assert_eq!(needing.len(), DETAILS_LIMIT - 1);
        assert!(!needing.contains(&"f0.gcode".to_owned()));
        assert!(!needing.contains(&format!("f{DETAILS_LIMIT}.gcode")));
        assert!(catalog.take_needing_details(|_| false).is_empty(), "asked for once until the next file list");
    }

    #[test]
    fn the_spool_of_the_last_print_is_known_only_for_a_print_with_one_spool() {
        let mut catalog = FileCatalog::default();
        catalog.set_entries(vec![entry("a.gcode"), entry("b.gcode")], "");
        let printed = |spool_ids: Vec<u32>| LastPrint { start_time: 2.0, spool_ids, ..LastPrint::default() };
        catalog.store_history(last_prints([("a.gcode", printed(vec![18])), ("b.gcode", printed(vec![18, 21]))]));
        catalog.store_spools([Spool { id: 18, ..Spool::default() }]);

        assert_eq!(catalog.info(&catalog.entries()[0]).spool.map(|spool| spool.id), Some(18));
        assert_eq!(catalog.info(&catalog.entries()[1]).spool, None);
    }

    #[test]
    fn a_changed_file_needs_its_details_again() {
        let mut catalog = FileCatalog::default();
        catalog.set_entries(vec![entry("a.gcode"), entry("b.gcode")], "");
        catalog.store_metadata(metadata("a.gcode"));
        catalog.store_metadata(metadata("b.gcode"));

        let changed = catalog.set_entries(vec![FileEntry { modified: 2.0, ..entry("a.gcode") }, entry("b.gcode")], "");

        assert_eq!(changed, ["a.gcode"]);
        assert_eq!(catalog.take_needing_details(|_| false), ["a.gcode"]);
        assert!(catalog.metadata("b.gcode").is_some());
    }

    #[test]
    fn a_file_without_metadata_is_asked_again_with_the_next_list() {
        let mut catalog = FileCatalog::default();
        catalog.set_entries(vec![entry("a.gcode")], "");
        assert_eq!(catalog.take_needing_details(|_| false), ["a.gcode"]);
        assert!(catalog.take_needing_details(|_| false).is_empty());

        catalog.set_entries(vec![entry("a.gcode")], "");
        assert_eq!(catalog.take_needing_details(|_| false), ["a.gcode"]);
    }

    #[test]
    fn a_thumbnail_that_did_not_arrive_is_asked_for_again_with_the_next_list() {
        let mut catalog = FileCatalog::default();
        let files = || vec![entry("arrived.gcode"), entry("missing.gcode"), entry("without.gcode")];
        catalog.set_entries(files(), "");
        catalog.take_needing_details(|_| false);
        let thumbnail = Thumbnail { width: 300, height: 300, relative_path: ".thumbs/a.png".into() };
        for path in ["arrived.gcode", "missing.gcode"] {
            catalog.store_metadata(FileMetadata { thumbnails: vec![thumbnail.clone()], ..metadata(path) });
        }
        catalog.store_metadata(metadata("without.gcode"));

        catalog.set_entries(files(), "");

        assert_eq!(catalog.take_needing_details(|path| path == "arrived.gcode"), ["missing.gcode"]);
    }

    #[test]
    fn a_file_that_left_the_list_is_forgotten_unless_it_is_the_shown_job() {
        let mut catalog = FileCatalog::default();
        catalog.set_entries(vec![entry("deleted.gcode"), entry("job.gcode"), entry("kept.gcode")], "");
        for path in ["deleted.gcode", "job.gcode", "kept.gcode"] {
            catalog.store_metadata(metadata(path));
        }

        let outdated = catalog.set_entries(vec![entry("kept.gcode")], "job.gcode");

        assert_eq!(outdated, ["deleted.gcode"]);
        assert!(catalog.metadata("deleted.gcode").is_none());
        assert!(catalog.metadata("job.gcode").is_some());
        assert!(catalog.metadata("kept.gcode").is_some());
    }

    #[test]
    fn metadata_of_a_file_outside_the_list_is_kept() {
        let mut catalog = FileCatalog::default();
        catalog.store_metadata(metadata("running.gcode"));

        assert!(catalog.metadata("running.gcode").is_some());
        assert!(catalog.take_needing_details(|_| false).is_empty());
    }

    #[test]
    fn a_file_printed_after_newer_uploads_moves_to_the_top() {
        let mut catalog = FileCatalog::default();
        let uploaded = |path: &str, modified: f64| FileEntry { modified, ..entry(path) };
        catalog.set_entries(
            vec![uploaded("new.gcode", 300.0), uploaded("mid.gcode", 200.0), uploaded("old.gcode", 100.0)],
            "",
        );

        catalog.store_history(PrintHistory {
            last_started: HashMap::from([("old.gcode".to_owned(), 400.0), ("mid.gcode".to_owned(), 150.0)]),
            ..PrintHistory::default()
        });

        let order: Vec<&str> = catalog.entries().iter().map(|entry| entry.path.as_str()).collect();
        assert_eq!(order, ["old.gcode", "new.gcode", "mid.gcode"]);
        assert_eq!(catalog.latest(&catalog.entries()[0]), 400.0);
        assert_eq!(catalog.latest(&catalog.entries()[2]), 200.0, "an older start does not count");
        catalog.set_entries(
            vec![uploaded("mid.gcode", 200.0), uploaded("old.gcode", 100.0), uploaded("newest.gcode", 500.0)],
            "",
        );
        let order: Vec<&str> = catalog.entries().iter().map(|entry| entry.path.as_str()).collect();
        assert_eq!(order, ["newest.gcode", "old.gcode", "mid.gcode"]);
    }

    #[test]
    fn a_file_shows_when_and_how_its_newest_print_ended() {
        let mut catalog = FileCatalog::default();
        let uploaded = |path: &str, modified: f64| FileEntry { modified, ..entry(path) };
        catalog.set_entries(vec![uploaded("cancelled.gcode", 300.0), uploaded("failed.gcode", 200.0)], "");
        catalog.store_history(PrintHistory {
            last_ended: HashMap::from([
                ("failed.gcode".to_owned(), ended(400.0, 500.0, JobOutcome::Failed)),
                ("cancelled.gcode".to_owned(), ended(310.0, 320.0, JobOutcome::Cancelled)),
            ]),
            ..PrintHistory::default()
        });

        let infos: Vec<(&str, Option<JobOutcome>, f64)> = catalog
            .entries()
            .iter()
            .map(|entry| catalog.info(entry))
            .map(|info| (info.entry.path.as_str(), info.last_outcome, info.date))
            .collect();
        assert_eq!(
            infos,
            [
                ("failed.gcode", Some(JobOutcome::Failed), 500.0),
                ("cancelled.gcode", Some(JobOutcome::Cancelled), 320.0),
            ]
        );
    }

    #[test]
    fn prints_of_a_file_before_it_changed_say_nothing_about_it() {
        let mut catalog = FileCatalog::default();
        let sliced_again = FileEntry { modified: 1000.0, ..entry("a.gcode") };
        catalog.set_entries(vec![sliced_again, entry("b.gcode")], "");
        let printed = LastPrint { start_time: 500.0, print_duration: 5.0, ..LastPrint::default() };
        catalog.store_history(PrintHistory {
            last_ended: HashMap::from([
                ("a.gcode".to_owned(), ended(500.0, 600.0, JobOutcome::Completed)),
                ("b.gcode".to_owned(), ended(500.0, 600.0, JobOutcome::Completed)),
            ]),
            ..last_prints([("a.gcode", printed.clone()), ("b.gcode", printed)])
        });

        let a = catalog.info(&catalog.entries()[0]);
        assert_eq!((a.last_print, a.last_outcome, a.date), (None, None, 1000.0));
        assert_eq!(catalog.last_print("a.gcode"), None);
        let b = catalog.info(&catalog.entries()[1]);
        assert_eq!((b.last_print.is_some(), b.last_outcome, b.date), (true, Some(JobOutcome::Completed), 600.0));
        assert!(catalog.last_print("b.gcode").is_some());
    }

    #[test]
    fn the_last_print_of_a_file_outside_the_list_checks_its_metadata() {
        let mut catalog = FileCatalog::default();
        catalog.store_metadata(FileMetadata { modified: 1000.0, ..metadata("running.gcode") });
        catalog.store_history(last_prints([(
            "running.gcode",
            LastPrint { start_time: 500.0, print_duration: 5.0, ..LastPrint::default() },
        )]));

        assert_eq!(catalog.last_print("running.gcode"), None);
    }
}
