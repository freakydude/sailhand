//! The check in the background: at most once a day on its own, at once when asked or when the channel changes. It
//! never blocks the start; the last result is kept in a small file of its own, so a restart neither checks again
//! nor loses the hint.

use super::UpdateChannel;
use super::release::{AvailableUpdate, Release, ReleaseVersion, newest_update};
use crate::atomic_file::write_atomically;
use crate::clock;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::{mpsc, watch};

/// Automatic checks are at least this far apart, also after one that failed.
pub const CHECK_INTERVAL: Duration = Duration::from_hours(24);
/// The window and the printer connection go first.
const START_DELAY: Duration = Duration::from_secs(20);
/// A network that hangs ends the check as failed instead of keeping it running.
const CHECK_TIMEOUT: Duration = Duration::from_secs(30);
/// The newest releases and pre-releases, for the channel beta.
const RELEASES_URL: &str = "https://api.github.com/repos/freakydude/sailhand/releases?per_page=10";
/// The latest release, for the channel stable: all pre-releases are kept, so it can lie beyond the first page of the
/// list. GitHub answers 404 while there is none.
const LATEST_RELEASE_URL: &str = "https://api.github.com/repos/freakydude/sailhand/releases/latest";

#[derive(Debug, Clone, PartialEq)]
pub enum UpdateStatus {
    Off,
    /// Waiting for the first check of this channel.
    NotChecked,
    Checking,
    UpToDate {
        checked_at: SystemTime,
    },
    Available {
        update: AvailableUpdate,
        checked_at: SystemTime,
    },
    /// The last check reached no answer; the next automatic one follows a day later.
    Failed {
        checked_at: SystemTime,
    },
}

/// What the check needs to know about this installation.
#[derive(Debug, Clone)]
pub struct CheckConfig {
    pub channel: UpdateChannel,
    /// Keeps the last result across restarts, e.g. `update-check.json` next to the settings.
    pub record_file: PathBuf,
    pub current: ReleaseVersion,
}

impl CheckConfig {
    /// For this build; `None` if its version cannot be compared ([`crate::VERSION`] is always `X.Y.Z`).
    pub fn for_this_build(channel: UpdateChannel, record_file: PathBuf) -> Option<Self> {
        let current = ReleaseVersion::parse(crate::VERSION)?;
        Some(Self { channel, record_file, current })
    }
}

enum Request {
    SetChannel(UpdateChannel),
    CheckNow,
}

/// Handle to the check running in the background; cheap to clone.
#[derive(Clone)]
pub struct UpdateCheck {
    requests: mpsc::UnboundedSender<Request>,
}

impl UpdateCheck {
    /// Starts the check against GitHub; the receiver follows its status.
    pub fn start(runtime: &tokio::runtime::Handle, config: CheckConfig) -> (Self, watch::Receiver<UpdateStatus>) {
        Self::start_with(runtime, config, fetch_releases)
    }

    fn start_with<F, Fut>(
        runtime: &tokio::runtime::Handle,
        config: CheckConfig,
        fetch: F,
    ) -> (Self, watch::Receiver<UpdateStatus>)
    where
        F: Fn() -> Fut + Send + 'static,
        Fut: Future<Output = Result<Vec<Release>, String>> + Send + 'static,
    {
        let (requests, requests_rx) = mpsc::unbounded_channel();
        let (status, statuses) = watch::channel(UpdateStatus::NotChecked);
        runtime.spawn(run(config, fetch, requests_rx, status));
        (Self { requests }, statuses)
    }

    /// Off ends the checks; another channel is checked at once.
    pub fn set_channel(&self, channel: UpdateChannel) {
        let _ = self.requests.send(Request::SetChannel(channel));
    }

    /// Checks now, whenever the last check was; does nothing while the channel is off.
    pub fn check_now(&self) {
        let _ = self.requests.send(Request::CheckNow);
    }
}

/// The last check, as kept in the record file.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct CheckRecord {
    /// Seconds since 1970.
    checked_at: u64,
    channel: Option<UpdateChannel>,
    /// The newest release found for that channel, also kept when a later check failed.
    update: Option<AvailableUpdate>,
    failed: bool,
}

impl CheckRecord {
    fn read(path: &Path) -> Self {
        let Ok(text) = std::fs::read_to_string(path) else { return Self::default() };
        serde_json::from_str(&text).unwrap_or_else(|error| {
            log::debug!("update check: ignoring {}: {error}", path.display());
            Self::default()
        })
    }

    fn checked_at(&self) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(self.checked_at)
    }

    /// Time until the next automatic check: none for a channel not checked yet, and none when the clock went back.
    fn next_check_in(&self, channel: UpdateChannel, now: SystemTime) -> Duration {
        if self.channel != Some(channel) {
            return Duration::ZERO;
        }
        now.duration_since(self.checked_at()).map_or(Duration::ZERO, |elapsed| CHECK_INTERVAL.saturating_sub(elapsed))
    }

    fn status(&self, channel: UpdateChannel, current: ReleaseVersion) -> UpdateStatus {
        if channel == UpdateChannel::Off {
            return UpdateStatus::Off;
        }
        if self.channel != Some(channel) {
            return UpdateStatus::NotChecked;
        }
        let checked_at = self.checked_at();
        // A found update is installed by now when this build is not older.
        let newer = self.update.as_ref().filter(|update| ReleaseVersion::parse(&update.version) > Some(current));
        match (newer, self.failed) {
            (Some(update), _) => UpdateStatus::Available { update: update.clone(), checked_at },
            (None, true) => UpdateStatus::Failed { checked_at },
            (None, false) => UpdateStatus::UpToDate { checked_at },
        }
    }
}

async fn run<F, Fut>(
    config: CheckConfig,
    fetch: F,
    mut requests: mpsc::UnboundedReceiver<Request>,
    status: watch::Sender<UpdateStatus>,
) where
    F: Fn() -> Fut,
    Fut: Future<Output = Result<Vec<Release>, String>>,
{
    let mut channel = config.channel;
    let mut record = CheckRecord::read(&config.record_file);
    status.send_replace(record.status(channel, config.current));
    let mut wait = START_DELAY.max(record.next_check_in(channel, SystemTime::now()));
    loop {
        let check = tokio::select! {
            () = tokio::time::sleep(wait), if channel != UpdateChannel::Off => true,
            request = requests.recv() => match request {
                None => return,
                Some(Request::CheckNow) => channel != UpdateChannel::Off,
                Some(Request::SetChannel(chosen)) => {
                    channel = chosen;
                    status.send_replace(record.status(channel, config.current));
                    channel != UpdateChannel::Off && record.channel != Some(channel)
                }
            },
        };
        if check {
            status.send_replace(UpdateStatus::Checking);
            let releases = tokio::time::timeout(CHECK_TIMEOUT, fetch())
                .await
                .unwrap_or_else(|_| Err(format!("no answer within {} s", CHECK_TIMEOUT.as_secs())));
            record = checked(&record, channel, &config, releases);
            save(&config.record_file, &record);
            status.send_replace(record.status(channel, config.current));
        }
        wait = record.next_check_in(channel, SystemTime::now());
    }
}

/// The record after a check; a failed one keeps the update found before for the same channel.
fn checked(
    before: &CheckRecord,
    channel: UpdateChannel,
    config: &CheckConfig,
    releases: Result<Vec<Release>, String>,
) -> CheckRecord {
    let checked_at = clock::since_epoch().as_secs();
    match releases {
        Ok(releases) => {
            let update = newest_update(&releases, channel, config.current);
            match &update {
                Some(update) => log::info!("update check: Sailhand {} is available", update.version),
                None => log::debug!("update check: up to date ({channel})"),
            }
            CheckRecord { checked_at, channel: Some(channel), update, failed: false }
        }
        Err(error) => {
            log::info!("update check failed: {error}");
            let update = before.update.clone().filter(|_| before.channel == Some(channel));
            CheckRecord { checked_at, channel: Some(channel), update, failed: true }
        }
    }
}

/// Written in the task itself: a few hundred bytes once a day.
fn save(path: &Path, record: &CheckRecord) {
    let text = serde_json::to_string_pretty(record).unwrap_or_default();
    if let Err(error) = write_atomically(path, &text, false) {
        log::info!("update check: cannot keep the result: {error}");
    }
}

/// The newest releases GitHub lists plus the latest release, which may appear twice. Without a token: 60 requests an
/// hour per address, far more than needed.
async fn fetch_releases() -> Result<Vec<Release>, String> {
    let user_agent = format!("sailhand/{}", crate::VERSION);
    // Reading the system's roots touches the file system once.
    let client = tokio::task::spawn_blocking(move || crate::moonraker::public_http_client(&user_agent))
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| error.to_string())?;
    let mut releases: Vec<Release> =
        github_json(&client, RELEASES_URL).await?.ok_or_else(|| "no release list".to_owned())?;
    if let Some(latest) = github_json(&client, LATEST_RELEASE_URL).await? {
        releases.push(latest);
    }
    Ok(releases)
}

/// The answer of the GitHub API at `url`; `None` for 404.
async fn github_json<T: DeserializeOwned>(client: &reqwest::Client, url: &str) -> Result<Option<T>, String> {
    let response = client
        .get(url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|error| error.to_string())?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    let body = response
        .error_for_status()
        .map_err(|error| error.to_string())?
        .bytes()
        .await
        .map_err(|error| error.to_string())?;
    serde_json::from_slice(&body).map(Some).map_err(|error| format!("unexpected answer: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::assert_matches;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    const HOUR: Duration = Duration::from_hours(1);

    fn release(tag: &str, prerelease: bool) -> Release {
        serde_json::from_value(serde_json::json!({
            "tag_name": tag,
            "prerelease": prerelease,
            "html_url": format!("https://github.com/freakydude/sailhand/releases/tag/{tag}"),
        }))
        .unwrap()
    }

    fn config(folder: &Path, channel: UpdateChannel) -> CheckConfig {
        CheckConfig {
            channel,
            record_file: folder.join("update-check.json"),
            current: ReleaseVersion::parse("0.8.0").unwrap(),
        }
    }

    fn seconds_ago(age: Duration) -> u64 {
        (SystemTime::now() - age).duration_since(UNIX_EPOCH).unwrap().as_secs()
    }

    type Answer = std::future::Ready<Result<Vec<Release>, String>>;

    /// A GitHub that answers with one release and one pre-release (or fails) and counts the requests.
    fn github(works: bool) -> (Arc<AtomicUsize>, impl Fn() -> Answer) {
        let calls = Arc::new(AtomicUsize::new(0));
        let counted = calls.clone();
        let fetch = move || {
            counted.fetch_add(1, Ordering::SeqCst);
            std::future::ready(if works {
                Ok(vec![release("v0.8.4", true), release("v0.8.0", false)])
            } else {
                Err("offline".to_owned())
            })
        };
        (calls, fetch)
    }

    /// Lets the paused clock run `duration` and the check task act on it.
    async fn pass(duration: Duration) {
        tokio::time::sleep(duration).await;
        for _ in 0..10 {
            tokio::task::yield_now().await;
        }
    }

    async fn settled(statuses: &mut watch::Receiver<UpdateStatus>) -> UpdateStatus {
        pass(Duration::ZERO).await;
        statuses.borrow_and_update().clone()
    }

    #[tokio::test(start_paused = true)]
    async fn the_first_check_waits_for_the_start_and_then_finds_the_update() {
        let folder = tempfile::tempdir().unwrap();
        let (calls, fetch) = github(true);
        let (_check, mut statuses) = UpdateCheck::start_with(
            &tokio::runtime::Handle::current(),
            config(folder.path(), UpdateChannel::Beta),
            fetch,
        );

        assert_eq!(settled(&mut statuses).await, UpdateStatus::NotChecked);
        pass(START_DELAY - Duration::from_secs(1)).await;
        assert_eq!(calls.load(Ordering::SeqCst), 0);

        pass(Duration::from_secs(1)).await;
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let UpdateStatus::Available { update, .. } = settled(&mut statuses).await else { panic!("no update") };
        assert_eq!(update.version, "0.8.4");
        assert_eq!(CheckRecord::read(&folder.path().join("update-check.json")).update, Some(update));
    }

    #[tokio::test(start_paused = true)]
    async fn a_recent_check_is_not_repeated_before_a_day_has_passed() {
        let folder = tempfile::tempdir().unwrap();
        let config = config(folder.path(), UpdateChannel::Stable);
        let record =
            CheckRecord { checked_at: seconds_ago(HOUR), channel: Some(UpdateChannel::Stable), ..Default::default() };
        std::fs::write(&config.record_file, serde_json::to_string(&record).unwrap()).unwrap();
        let (calls, fetch) = github(true);
        let (_check, mut statuses) = UpdateCheck::start_with(&tokio::runtime::Handle::current(), config, fetch);

        assert_matches!(settled(&mut statuses).await, UpdateStatus::UpToDate { .. });
        pass(CHECK_INTERVAL - 2 * HOUR).await;
        assert_eq!(calls.load(Ordering::SeqCst), 0);

        pass(2 * HOUR).await;
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn a_failed_check_is_silent_and_waits_a_day_too() {
        let folder = tempfile::tempdir().unwrap();
        let (calls, fetch) = github(false);
        let (_check, mut statuses) = UpdateCheck::start_with(
            &tokio::runtime::Handle::current(),
            config(folder.path(), UpdateChannel::Beta),
            fetch,
        );

        pass(START_DELAY).await;
        assert_matches!(settled(&mut statuses).await, UpdateStatus::Failed { .. });
        pass(CHECK_INTERVAL - HOUR).await;
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        pass(HOUR).await;
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[tokio::test(start_paused = true)]
    async fn asking_checks_at_once_and_off_never_checks() {
        let folder = tempfile::tempdir().unwrap();
        let (calls, fetch) = github(true);
        let (check, mut statuses) = UpdateCheck::start_with(
            &tokio::runtime::Handle::current(),
            config(folder.path(), UpdateChannel::Off),
            fetch,
        );

        assert_eq!(settled(&mut statuses).await, UpdateStatus::Off);
        check.check_now();
        pass(2 * CHECK_INTERVAL).await;
        assert_eq!(calls.load(Ordering::SeqCst), 0);

        check.set_channel(UpdateChannel::Stable);
        pass(Duration::ZERO).await;
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_matches!(settled(&mut statuses).await, UpdateStatus::UpToDate { .. });

        check.check_now();
        pass(Duration::ZERO).await;
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn a_failed_check_keeps_the_update_found_before() {
        let folder = tempfile::tempdir().unwrap();
        let config = config(folder.path(), UpdateChannel::Beta);
        let found = checked(&CheckRecord::default(), UpdateChannel::Beta, &config, Ok(vec![release("v0.8.4", true)]));

        let failed = checked(&found, UpdateChannel::Beta, &config, Err("offline".to_owned()));

        assert_matches!(failed.status(UpdateChannel::Beta, config.current), UpdateStatus::Available { .. });
        let other_channel = checked(&found, UpdateChannel::Stable, &config, Err("offline".to_owned()));
        assert_matches!(other_channel.status(UpdateChannel::Stable, config.current), UpdateStatus::Failed { .. });
    }

    #[test]
    fn an_installed_update_is_no_longer_offered() {
        let record = CheckRecord {
            checked_at: seconds_ago(HOUR),
            channel: Some(UpdateChannel::Beta),
            update: Some(AvailableUpdate {
                version: "0.8.4".to_owned(),
                prerelease: true,
                page_url: String::new(),
                apk_url: None,
            }),
            failed: false,
        };

        let installed = ReleaseVersion::parse("0.8.4").unwrap();

        assert_matches!(record.status(UpdateChannel::Beta, installed), UpdateStatus::UpToDate { .. });
        assert_eq!(record.status(UpdateChannel::Stable, installed), UpdateStatus::NotChecked);
    }

    #[test]
    fn the_next_check_follows_the_last_one_by_a_day() {
        // Whole seconds, as the record keeps them.
        let now = UNIX_EPOCH + Duration::from_secs(seconds_ago(Duration::ZERO));
        let record = |age: Duration| CheckRecord {
            checked_at: (now - age).duration_since(UNIX_EPOCH).unwrap().as_secs(),
            channel: Some(UpdateChannel::Stable),
            ..Default::default()
        };

        assert_eq!(record(HOUR).next_check_in(UpdateChannel::Stable, now), CHECK_INTERVAL - HOUR);
        assert_eq!(record(2 * CHECK_INTERVAL).next_check_in(UpdateChannel::Stable, now), Duration::ZERO);
        assert_eq!(record(HOUR).next_check_in(UpdateChannel::Beta, now), Duration::ZERO);
        // The clock went back: the record lies in the future.
        assert_eq!(record(Duration::ZERO).next_check_in(UpdateChannel::Stable, now - HOUR), Duration::ZERO);
    }
}

/// Against the real GitHub: `cargo test -p sailhand-core -- --ignored reaches_github`.
#[cfg(test)]
mod network_tests {
    use super::*;

    #[tokio::test]
    #[ignore = "needs the internet"]
    async fn reaches_github() {
        let releases = fetch_releases().await.unwrap();

        assert!(
            releases.iter().any(|release| !release.prerelease && ReleaseVersion::parse(&release.tag_name).is_some())
        );
    }
}
