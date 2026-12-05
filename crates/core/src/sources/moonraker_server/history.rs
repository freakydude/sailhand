//! Moonraker's `history` component: the jobs printed so far, the last completed and the last ended print per file and
//! the newest job.

use crate::moonraker::Call;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;

/// What the last completed print of a file measured, from the Moonraker job history.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LastPrint {
    /// When the print started (Unix seconds); a file changed after it is another file (see
    /// [`crate::domain::file_catalog`]).
    pub start_time: f64,
    /// Seconds spent printing, without paused and idle time.
    pub print_duration: f64,
    /// Filament length in millimeters.
    pub filament_used: f64,
    /// Spoolman spools the job used (`auxiliary_data`); empty without Spoolman.
    pub spool_ids: Vec<u32>,
}

#[derive(Deserialize)]
struct AuxiliaryEntry {
    #[serde(default)]
    name: String,
    #[serde(default)]
    value: Value,
}

/// How a job ended. Moonraker's `completed` and `cancelled` are what they say; every other outcome is a failure
/// (`error`, `klippy_shutdown`, `klippy_disconnect`, `server_exit`, `interrupted`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobOutcome {
    Completed,
    Cancelled,
    Failed,
}

impl JobOutcome {
    /// The outcome of an ended job's status; `in_progress` has none.
    pub fn of(status: &str) -> Option<Self> {
        match status {
            "in_progress" => None,
            "completed" => Some(Self::Completed),
            "cancelled" => Some(Self::Cancelled),
            _ => Some(Self::Failed),
        }
    }
}

/// The newest ended job of a file: when it ran and how it ended.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EndedJob {
    /// Unix seconds.
    pub start_time: f64,
    /// Unix seconds.
    pub end_time: f64,
    pub outcome: JobOutcome,
}

/// The newest job of the history once it has ended, for the end of the print the print page shows (see
/// [`crate::domain::job_end`]).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FinishedJob {
    pub filename: String,
    /// Moonraker's status: `completed`, `cancelled`, `error`, `klippy_shutdown`, `klippy_disconnect`, ...
    pub status: String,
    /// Unix seconds.
    pub end_time: f64,
    /// Seconds spent printing, without heating before the first extrusion and without pauses.
    pub print_duration: f64,
    /// Seconds from the start to the end, with heating and pauses.
    pub total_duration: f64,
    /// Filament length in millimeters.
    pub filament_used: f64,
    /// Spoolman spools the job used (`auxiliary_data`); empty without Spoolman.
    pub spool_ids: Vec<u32>,
}

impl FinishedJob {
    pub fn outcome(&self) -> JobOutcome {
        JobOutcome::of(&self.status).unwrap_or(JobOutcome::Failed)
    }
}

/// The job history as far as the UI uses it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PrintHistory {
    pub last_prints: HashMap<String, LastPrint>,
    /// When each file was last started, whatever became of that print; Unix seconds.
    pub last_started: HashMap<String, f64>,
    /// The newest ended job of each file, whatever its outcome.
    pub last_ended: HashMap<String, EndedJob>,
    pub newest: Option<FinishedJob>,
}

/// Jobs the history asks for.
const PRINT_HISTORY_LIMIT: u32 = 300;

/// `server.history.list`.
pub fn list_call() -> Call {
    Call::with("server.history.list", json!({ "limit": PRINT_HISTORY_LIMIT }))
}

pub fn parse_print_history(result: &Value) -> PrintHistory {
    let jobs: Vec<HistoryJob> =
        result.get("jobs").and_then(|jobs| serde_json::from_value(jobs.clone()).ok()).unwrap_or_default();
    PrintHistory {
        last_prints: last_completed_prints(&jobs),
        last_started: last_starts(&jobs),
        last_ended: last_ended_jobs(&jobs),
        newest: jobs.first().and_then(HistoryJob::finished),
    }
}

#[derive(Deserialize)]
struct HistoryJob {
    #[serde(default)]
    filename: String,
    #[serde(default)]
    status: String,
    #[serde(default)]
    start_time: Option<f64>,
    #[serde(default)]
    end_time: Option<f64>,
    #[serde(default)]
    print_duration: f64,
    #[serde(default)]
    total_duration: f64,
    #[serde(default)]
    filament_used: f64,
    #[serde(default)]
    auxiliary_data: Vec<AuxiliaryEntry>,
}

impl HistoryJob {
    fn spool_ids(&self) -> Vec<u32> {
        self.auxiliary_data
            .iter()
            .filter(|entry| entry.name == "spool_ids")
            .filter_map(|entry| entry.value.as_array())
            .flatten()
            .filter_map(|id| id.as_u64().and_then(|id| u32::try_from(id).ok()))
            .collect()
    }

    /// A job that is still running has no end time yet (`null`).
    fn end_time(&self) -> Option<f64> {
        self.end_time.filter(|_| JobOutcome::of(&self.status).is_some())
    }

    fn finished(&self) -> Option<FinishedJob> {
        let end_time = self.end_time()?;
        Some(FinishedJob {
            filename: self.filename.clone(),
            status: self.status.clone(),
            end_time,
            print_duration: self.print_duration,
            total_duration: self.total_duration,
            filament_used: self.filament_used,
            spool_ids: self.spool_ids(),
        })
    }
}

/// The newest completed job per file; `server.history.list` returns the newest job first. Cancelled and failed
/// jobs are left out because their duration and filament say nothing about a whole print.
fn last_completed_prints(jobs: &[HistoryJob]) -> HashMap<String, LastPrint> {
    let mut last_prints = HashMap::new();
    for job in jobs.iter().filter(|job| job.status == "completed" && job.print_duration > 0.0) {
        last_prints.entry(job.filename.clone()).or_insert(LastPrint {
            start_time: job.start_time.unwrap_or_default(),
            print_duration: job.print_duration,
            filament_used: job.filament_used,
            spool_ids: job.spool_ids(),
        });
    }
    last_prints
}

/// The start of the newest job per file, also of one that was cancelled or is still running.
fn last_starts(jobs: &[HistoryJob]) -> HashMap<String, f64> {
    let mut starts = HashMap::new();
    for job in jobs {
        if let Some(start) = job.start_time {
            starts.entry(job.filename.clone()).or_insert(start);
        }
    }
    starts
}

/// The newest ended job per file, also one that was cancelled or failed.
fn last_ended_jobs(jobs: &[HistoryJob]) -> HashMap<String, EndedJob> {
    let mut ended = HashMap::new();
    for job in jobs {
        let (Some(start_time), Some(end_time), Some(outcome)) =
            (job.start_time, job.end_time(), JobOutcome::of(&job.status))
        else {
            continue;
        };
        ended.entry(job.filename.clone()).or_insert(EndedJob { start_time, end_time, outcome });
    }
    ended
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn last_completed_prints_of(result: Value) -> HashMap<String, LastPrint> {
        parse_print_history(&result).last_prints
    }

    #[test]
    fn the_newest_job_is_the_first_of_the_list() {
        let history = parse_print_history(&json!({ "jobs": [
            { "filename": "a.gcode", "status": "cancelled", "end_time": 1_700_000_600.0, "print_duration": 50.0,
              "total_duration": 300.0, "filament_used": 100.0,
              "auxiliary_data": [{ "provider": "spoolman", "name": "spool_ids", "value": [18] }] },
            { "filename": "a.gcode", "status": "completed", "end_time": 1_600_000_000.0 }
        ] }));

        assert_eq!(
            history.newest,
            Some(FinishedJob {
                filename: "a.gcode".into(),
                status: "cancelled".into(),
                end_time: 1_700_000_600.0,
                print_duration: 50.0,
                total_duration: 300.0,
                filament_used: 100.0,
                spool_ids: vec![18],
            })
        );
    }

    #[test]
    fn a_running_job_has_not_ended() {
        let history = parse_print_history(&json!({ "jobs": [
            { "filename": "a.gcode", "status": "in_progress", "end_time": null }
        ] }));

        assert_eq!(history.newest, None);
    }

    #[test]
    fn last_completed_print_is_the_newest_one_that_finished() {
        let last_prints = last_completed_prints_of(json!({
            "count": 4,
            "jobs": [
                { "filename": "a.gcode", "status": "cancelled", "print_duration": 50.0, "filament_used": 100.0 },
                { "filename": "a.gcode", "status": "completed", "print_duration": 900.0, "filament_used": 2000.0 },
                { "filename": "a.gcode", "status": "completed", "print_duration": 1000.0, "filament_used": 2100.0 },
                { "filename": "b.gcode", "status": "error", "print_duration": 10.0, "filament_used": 5.0 }
            ]
        }));

        assert_eq!(last_prints.len(), 1);
        assert_eq!(
            last_prints["a.gcode"],
            LastPrint { print_duration: 900.0, filament_used: 2000.0, ..LastPrint::default() }
        );
    }

    #[test]
    fn the_spools_of_a_job_come_from_the_auxiliary_data() {
        let last_prints = last_completed_prints_of(json!({ "jobs": [{
            "filename": "a.gcode", "status": "completed", "print_duration": 900.0, "filament_used": 2000.0,
            "auxiliary_data": [
                { "provider": "other", "name": "other", "value": [9] },
                { "provider": "spoolman", "name": "spool_ids", "value": [18, 21], "units": null }
            ]
        }] }));

        assert_eq!(last_prints["a.gcode"].spool_ids, [18, 21]);
    }

    #[test]
    fn history_without_jobs_is_empty() {
        assert_eq!(parse_print_history(&json!({})), PrintHistory::default());
    }

    #[test]
    fn the_newest_start_of_each_file_counts_whatever_became_of_it() {
        let history = parse_print_history(&json!({ "jobs": [
            { "filename": "a.gcode", "status": "cancelled", "start_time": 300.0 },
            { "filename": "b.gcode", "status": "completed", "start_time": 200.0, "end_time": 250.0 },
            { "filename": "a.gcode", "status": "completed", "start_time": 100.0, "end_time": 150.0 },
        ] }));

        assert_eq!(history.last_started.get("a.gcode"), Some(&300.0));
        assert_eq!(history.last_started.get("b.gcode"), Some(&200.0));
    }

    #[test]
    fn the_newest_ended_job_of_each_file_tells_how_it_ended() {
        let history = parse_print_history(&json!({ "jobs": [
            { "filename": "a.gcode", "status": "in_progress", "start_time": 500.0, "end_time": null },
            { "filename": "a.gcode", "status": "cancelled", "start_time": 300.0, "end_time": 350.0 },
            { "filename": "b.gcode", "status": "klippy_shutdown", "start_time": 200.0, "end_time": 250.0 },
            { "filename": "a.gcode", "status": "completed", "start_time": 100.0, "end_time": 150.0 },
            { "filename": "c.gcode", "status": "completed", "start_time": 50.0, "end_time": 90.0 },
        ] }));

        let ended = |path: &str| history.last_ended.get(path).copied();
        assert_eq!(
            ended("a.gcode"),
            Some(EndedJob { start_time: 300.0, end_time: 350.0, outcome: JobOutcome::Cancelled })
        );
        assert_eq!(ended("b.gcode").map(|job| job.outcome), Some(JobOutcome::Failed));
        assert_eq!(ended("c.gcode").map(|job| job.outcome), Some(JobOutcome::Completed));
    }
}
