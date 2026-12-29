//! Queries the display asks Moonraker for: files, history, Spoolman, power devices and more.

use super::downloads::LoadError;
use super::print_picture::{FileAccess, PrinterArchive, facts_of};
use super::retry::RetryDelay;
use super::session::Session;
use super::{Event, QUERY_TIMEOUT, Query};
use crate::moonraker::{Call, Connection};
use crate::sources::moonraker_server::files::{self, FileMetadata, ThumbnailImage};
use crate::sources::moonraker_server::gcode_store;
use crate::sources::moonraker_server::history;
use crate::sources::moonraker_server::machine;
use crate::sources::moonraker_server::power;
use crate::sources::moonraker_server::server_info::ServerComponents;
use crate::sources::moonraker_server::temperature_store;
use crate::sources::moonraker_server::update_manager;
use crate::sources::spoolman;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tokio::sync::{Semaphore, mpsc};
use tokio::task::{AbortHandle, JoinSet};

/// Then the thumbnail is left out until the file is asked for again: with the next list or at the start of its print.
const THUMBNAIL_ATTEMPTS: u32 = 5;
const LONGEST_THUMBNAIL_PAUSE: Duration = Duration::from_mins(1);

impl Session<'_> {
    pub(super) fn answer(&self, query: Query) {
        if let Some(component) = missing_component(&query, &self.components) {
            log::debug!("{query:?} not asked: Moonraker has no {component} component");
            return;
        }
        if let Query::FileDetails { filename } = &query {
            self.answer_file_details(filename, &query);
            return;
        }
        let connection = self.connection.waiting_up_to(QUERY_TIMEOUT);
        let archive = self.watches.pictures.archive().cloned();
        let events = self.outputs.events.clone();
        let gate = self.queries.pass(&query);
        let lane_spools = self.spoolman_lane_spools.clone().unwrap_or_default();
        self.queries.spawn(async move {
            let answer = fetch(&connection, archive.as_ref(), &query, &lane_spools);
            match tokio::time::timeout(QUERY_TIMEOUT, answer).await {
                Ok(Ok(results)) => gate.send(&events, results),
                Ok(Err(error)) => log::info!("query {query:?} failed: {error}"),
                Err(_) => log::info!("query {query:?} timed out"),
            }
        });
    }

    /// The metadata go out as soon as they are there: print time and filaments must not wait for a picture that takes
    /// long over a thin line.
    fn answer_file_details(&self, filename: &str, query: &Query) {
        let details = FileDetails {
            filename: filename.to_owned(),
            access: self.file_access(),
            archive: self.watches.pictures.archive().cloned(),
            thumbnail_turns: self.thumbnails.clone(),
        };
        let turns = self.file_details.clone();
        let events = self.outputs.events.clone();
        let gate = self.queries.pass(query);
        self.queries.spawn_for_file(filename, async move {
            let turn = turns.acquire().await;
            // A file's name only goes to the verbose log.
            let metadata = match files::fetch_metadata(&details.access.downloads.connection, &details.filename).await {
                Ok(Some(metadata)) => metadata,
                Ok(None) => {
                    return gate.send(&events, vec![Event::FileWithoutMetadata { filename: details.filename }]);
                }
                Err(error) => return log::debug!("no metadata of {}: {error}", details.filename),
            };
            drop(turn);
            gate.send(&events, vec![Event::FileMetadata(Box::new(metadata.clone()))]);
            if let Some(picture) = details.picture(&metadata).await {
                gate.send(&events, vec![picture]);
            }
        });
    }
}

/// What it takes to answer [`Query::FileDetails`].
struct FileDetails {
    filename: String,
    access: FileAccess,
    archive: Option<PrinterArchive>,
    thumbnail_turns: Arc<Semaphore>,
}

impl FileDetails {
    /// [`Event::Thumbnail`] with the own picture of the file if one is kept, else with the slicer's.
    async fn picture(&self, metadata: &FileMetadata) -> Option<Event> {
        let thumbnail = |image, is_own| Event::Thumbnail { filename: self.filename.clone(), image, is_own };
        if let Some(own) = self.own_picture(metadata).await {
            return Some(thumbnail(own, true));
        }
        let slicers = self.slicers_picture(metadata).await;
        // The own one may have been drawn during the download; then the slicer's must not come after it.
        match self.own_picture(metadata).await {
            Some(own) => Some(thumbnail(own, true)),
            None => Some(thumbnail(slicers?, false)),
        }
    }

    async fn own_picture(&self, metadata: &FileMetadata) -> Option<ThumbnailImage> {
        let (archive, facts) = (self.archive.clone()?, facts_of(metadata, self.access.filament_diameter));
        on_disk(move || archive.portrait(&facts)).await.ok().flatten()
    }

    async fn slicers_picture(&self, metadata: &FileMetadata) -> Option<ThumbnailImage> {
        let path = metadata.thumbnail_path()?;
        let data = match self.thumbnail(&path).await {
            Ok(data) => data,
            Err(error) => {
                log::debug!("thumbnail of {} unavailable: {error}", self.filename);
                return None;
            }
        };
        let image = ThumbnailImage::decode(&data);
        if image.is_none() {
            log::debug!("thumbnail of {} cannot be decoded", self.filename);
        }
        image
    }

    /// Tries again after a break, but not for a thumbnail that is gone.
    async fn thumbnail(&self, path: &str) -> Result<Vec<u8>, LoadError> {
        let mut pause = RetryDelay::up_to(LONGEST_THUMBNAIL_PAUSE);
        let mut attempt = 1;
        loop {
            match self.thumbnail_in_turn(path).await {
                Err(LoadError::Failed(error)) if attempt < THUMBNAIL_ATTEMPTS => {
                    log::debug!("thumbnail of {} broke off, trying again: {error}", self.filename);
                }
                result => return result,
            }
            attempt += 1;
            tokio::time::sleep(pause.take()).await;
        }
    }

    async fn thumbnail_in_turn(&self, path: &str) -> Result<Vec<u8>, LoadError> {
        let _turn = self.thumbnail_turns.acquire().await;
        self.access.downloads.get(path).await
    }
}

/// The queries of one session. Their answers pass only while the session lives: after a switch to another printer (or
/// a reconnect) a late answer would land in the caches of the one shown now. Ending the session also stops the
/// queries still running. Of two runs of the same query the answer of the later one wins: each run makes several
/// calls, so an earlier run can finish last and would bring back a state already replaced (an active spool set
/// while it ran).
pub(super) struct SessionQueries {
    answers: Arc<Mutex<Answers>>,
    tasks: Mutex<JoinSet<()>>,
    /// Per file the run that fetches its details.
    files: Mutex<HashMap<String, AbortHandle>>,
}

#[derive(Default)]
struct Answers {
    closed: bool,
    last_started: u64,
    /// Per query the start number of the run whose answer passed last.
    last_passed: HashMap<Query, u64>,
}

impl SessionQueries {
    pub(super) fn new() -> Self {
        Self { answers: Arc::default(), tasks: Mutex::default(), files: Mutex::default() }
    }

    /// Call when the query starts: its number orders it against other runs of the same query.
    fn pass(&self, query: &Query) -> AnswerPass {
        let mut answers = lock(&self.answers);
        answers.last_started += 1;
        AnswerPass { answers: self.answers.clone(), query: query.clone(), started: answers.last_started }
    }

    fn spawn(&self, query: impl Future<Output = ()> + Send + 'static) -> AbortHandle {
        let mut tasks = lock(&self.tasks);
        while tasks.try_join_next().is_some() {}
        tasks.spawn(query)
    }

    /// Ends an earlier run for the same file: its thumbnail would be loaded twice, and dropped by the gate.
    fn spawn_for_file(&self, filename: &str, query: impl Future<Output = ()> + Send + 'static) {
        let mut files = lock(&self.files);
        files.retain(|_, run| !run.is_finished());
        if let Some(earlier) = files.insert(filename.to_owned(), self.spawn(query)) {
            earlier.abort();
        }
    }
}

impl Drop for SessionQueries {
    fn drop(&mut self) {
        lock(&self.answers).closed = true;
    }
}

/// Lets a query's answer through while its session lives and no later run of the query has answered.
struct AnswerPass {
    answers: Arc<Mutex<Answers>>,
    query: Query,
    started: u64,
}

impl AnswerPass {
    /// Holds the lock while sending, so an answer is either queued before the session ends (and thus before the next
    /// session's events) or not at all, and two runs of a query queue in the order they decided.
    fn send(&self, events: &mpsc::UnboundedSender<Event>, answer: Vec<Event>) {
        let mut answers = lock(&self.answers);
        if answers.closed {
            return;
        }
        let last_passed = answers.last_passed.entry(self.query.clone()).or_default();
        if *last_passed > self.started {
            log::debug!("dropped the answer to {:?}: a later run answered first", self.query);
            return;
        }
        *last_passed = self.started;
        answer.into_iter().for_each(|event| {
            let _ = events.send(event);
        });
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The Moonraker component a query needs, when this Moonraker has not loaded it; without it the method is unknown.
fn missing_component(query: &Query, components: &ServerComponents) -> Option<&'static str> {
    match query {
        Query::PrintHistory if !components.history => Some("history"),
        Query::Spoolman | Query::SpoolList if !components.spoolman => Some("spoolman"),
        Query::PowerDevices if !components.power => Some("power"),
        Query::Updates if !components.update_manager => Some("update_manager"),
        _ => None,
    }
}

async fn fetch(
    connection: &Connection,
    archive: Option<&PrinterArchive>,
    query: &Query,
    lane_spools: &[u32],
) -> Result<Vec<Event>, String> {
    let call =
        |call: Call| async move { connection.call(call.method, call.params).await.map_err(|error| error.to_string()) };
    let events = match query {
        Query::Files => {
            let mut files = files::parse_file_list(&call(files::list_call()).await?);
            if let Some(archive) = archive.cloned() {
                files = on_disk(move || {
                    archive.reconcile(&files);
                    files
                })
                .await?;
            }
            vec![Event::Files(files)]
        }
        // Answered in two parts, see `answer_file_details`.
        Query::FileDetails { .. } => Vec::new(),
        Query::PrintHistory => {
            vec![Event::PrintHistory(history::parse_print_history(&call(history::list_call()).await?))]
        }
        Query::Spoolman => vec![Event::Spoolman(Box::new(spoolman::fetch_state(connection, lane_spools).await?))],
        Query::SpoolList => vec![Event::SpoolList(spoolman::fetch_spool_list(connection).await?)],
        // Answered by the session itself: the values belong into its state.
        Query::ChangerCalibration => Vec::new(),
        Query::PowerDevices => {
            vec![Event::PowerDevices(power::parse_power_devices(&call(power::devices_call()).await?))]
        }
        Query::Updates => update_status_events(&call(update_manager::status_call()).await?),
        Query::ConsoleHistory => {
            vec![Event::ConsoleHistory(gcode_store::parse_gcode_store(&call(gcode_store::history_call()).await?))]
        }
        Query::HostNetwork => {
            vec![Event::HostNetwork(machine::parse_host_network(&call(machine::system_info_call()).await?))]
        }
        Query::TemperatureHistory => vec![Event::TemperatureHistory(temperature_store::parse_temperature_store(
            &call(temperature_store::store_call()).await?,
        ))],
    };
    Ok(events)
}

/// Away from the threads of the runtime, which the connection needs.
async fn on_disk<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    tokio::task::spawn_blocking(work).await.map_err(|error| error.to_string())
}

/// The versions and whether the update manager is busy, from `machine.update.status` or `notify_update_refreshed`.
pub(super) fn update_status_events(status: &Value) -> Vec<Event> {
    vec![
        Event::Updates(update_manager::parse_update_status(status)),
        Event::UpdateManagerBusy(update_manager::is_busy(status)),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Voron's Moonraker has no `[power]` section and answered `machine.device_power.devices` with
    /// "Method not found".
    #[test]
    fn a_query_waits_for_its_component() {
        let none = ServerComponents::default();
        assert_eq!(missing_component(&Query::PowerDevices, &none), Some("power"));
        assert_eq!(missing_component(&Query::PrintHistory, &none), Some("history"));
        assert_eq!(missing_component(&Query::SpoolList, &none), Some("spoolman"));
        assert_eq!(missing_component(&Query::Updates, &none), Some("update_manager"));
        assert_eq!(missing_component(&Query::Files, &none), None);

        let power = ServerComponents { power: true, ..ServerComponents::default() };
        assert_eq!(missing_component(&Query::PowerDevices, &power), None);
    }

    #[tokio::test]
    async fn answers_pass_only_while_the_session_lives() {
        let (events, mut received) = mpsc::unbounded_channel();
        let queries = SessionQueries::new();
        let pass = queries.pass(&Query::Spoolman);
        pass.send(&events, vec![Event::SpoolmanChanged]);

        drop(queries);
        pass.send(&events, vec![Event::SpoolmanChanged]);

        assert_eq!(received.try_recv(), Ok(Event::SpoolmanChanged));
        assert!(received.try_recv().is_err());
    }

    /// CI 2026-11-24: a Spoolman query started before a load answered after the one the load's
    /// `notify_active_spool_set` started, and brought the old active spool back.
    #[tokio::test]
    async fn an_earlier_run_of_a_query_answering_last_is_dropped() {
        let (events, mut received) = mpsc::unbounded_channel();
        let queries = SessionQueries::new();
        let earlier = queries.pass(&Query::Spoolman);
        let other_query = queries.pass(&Query::Files);
        let later = queries.pass(&Query::Spoolman);

        later.send(&events, vec![Event::UpdateManagerBusy(false)]);
        earlier.send(&events, vec![Event::UpdateManagerBusy(true)]);
        other_query.send(&events, vec![Event::Files(Vec::new())]);

        assert_eq!(received.try_recv(), Ok(Event::UpdateManagerBusy(false)));
        assert_eq!(received.try_recv(), Ok(Event::Files(Vec::new())), "another query keeps its answer");
        assert!(received.try_recv().is_err());
    }

    #[tokio::test]
    async fn a_later_run_for_the_same_file_ends_the_earlier_one() {
        let queries = SessionQueries::new();
        let run_for = |filename| {
            let (alive, ended) = tokio::sync::oneshot::channel::<()>();
            queries.spawn_for_file(filename, async move {
                std::future::pending::<()>().await;
                drop(alive);
            });
            ended
        };
        let earlier = run_for("a.gcode");
        let mut other = run_for("b.gcode");
        let mut later = run_for("a.gcode");

        assert!(earlier.await.is_err());
        for goes_on in [&mut other, &mut later] {
            assert_eq!(goes_on.try_recv(), Err(tokio::sync::oneshot::error::TryRecvError::Empty));
        }
    }

    #[tokio::test]
    async fn ending_the_session_stops_its_queries() {
        let queries = SessionQueries::new();
        let (finished, was_finished) = tokio::sync::oneshot::channel::<()>();
        queries.spawn(async move {
            std::future::pending::<()>().await;
            let _ = finished.send(());
        });

        drop(queries);

        assert!(was_finished.await.is_err(), "the query should have been aborted");
    }
}
