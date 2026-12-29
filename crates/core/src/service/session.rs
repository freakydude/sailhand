//! One connection to Moonraker: reconnecting, handshake and login, subscription and the loop that serves requests.

use super::Snapshot;
use super::dispatch::{RunAnswer, console_line};
use super::downloads::Downloads;
use super::flow_record::{FlowRecorder, FlowRecording, HeaderFacts};
use super::print_picture::{FileAccess, PictureFeed, PrinterArchive};
use super::queries::{SessionQueries, update_status_events};
use super::retry::RetryDelay;
use super::trail;
use super::{
    ACCESS_CHECK_INTERVAL, Access, CLIENT_NAME, EmergencyLine, Event, KLIPPY_POLL_INTERVAL, Outputs,
    PARALLEL_FILE_DETAILS, QUERY_TIMEOUT, Query, Request, SPOOLMAN_POLL_INTERVAL, ServiceFiles, SessionEnd,
    WLED_POLL_INTERVAL,
};
use crate::clock;
use crate::commands::CommandError;
use crate::credentials::{Credential, CredentialStore};
use crate::domain::machine_tree::MachineTree;
use crate::domain::print_picture::PrintMoment;
use crate::moonraker::access::{self, AccessError};
use crate::moonraker::{
    CallError, CertificateFingerprint, Connection, ConnectionState, Endpoint, Notification, Tls, UntrustedCertificate,
};
use crate::sources::compat;
use crate::sources::happy_hare;
use crate::sources::happy_hare::PauseTimers;
use crate::sources::klipper::command_status;
use crate::sources::klipper::{FanWatch, HeightWatch, JobWatch, KlippyState, PendingMoves, PendingTargets, PrintState};
use crate::sources::moonraker_server::files;
use crate::sources::moonraker_server::gcode_store::ConsoleKind;
use crate::sources::moonraker_server::update_manager;
use crate::sources::moonraker_server::wled::{self, WledStrip};
use crate::sources::moonraker_server::{ServerComponents, server_info};
use crate::sources::spoolman;
use crate::sources::{ObjectStore, PrinterStatus, Sources};
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::{Semaphore, mpsc};
use tokio_tungstenite::tungstenite;

pub(super) async fn run(
    mut endpoint: Endpoint,
    credentials: CredentialStore,
    ServiceFiles { recording, pictures: archive }: ServiceFiles,
    mut requests: mpsc::UnboundedReceiver<Request>,
    outputs: Outputs,
    emergency: EmergencyLine,
) {
    // The last failure of connecting or of the handshake, logged once (`report_once`).
    let mut reported_failure: Option<String> = None;
    let mut retry_delay = RetryDelay::default();
    let archive_of = |endpoint: &Endpoint| archive.as_ref().map(|archive| archive.of_printer(endpoint));
    let feed = PictureFeed::new(outputs.pictures.clone(), outputs.events.clone(), archive_of(&endpoint));
    let mut watches = PrintWatches::new(feed);
    loop {
        publish_connection(&outputs, &endpoint, ConnectionState::Connecting);
        let end = match open(&endpoint, &credentials).await {
            Ok((opened, notifications)) => {
                let (wled_answers, wled_answers_rx) = mpsc::unbounded_channel();
                let (run_answers, run_answers_rx) = mpsc::unbounded_channel();
                let answers = Answers { wled: wled_answers, runs: run_answers };
                let session = Session::new(
                    opened,
                    endpoint.clone(),
                    &credentials,
                    &outputs,
                    &mut watches,
                    answers,
                    recording.clone(),
                );
                let queues = AnswerQueues { wled: wled_answers_rx, runs: run_answers_rx };
                session
                    .run(notifications, queues, &mut requests, &mut reported_failure, &mut retry_delay, &emergency)
                    .await
            }
            Err(OpenError::Untrusted(certificate)) => {
                reported_failure = None;
                log::warn!("{} presented an untrusted certificate ({})", endpoint.display(), certificate.fingerprint);
                SessionEnd::Untrusted(certificate)
            }
            Err(OpenError::AddressRefused) => {
                report_once(&mut reported_failure, "address refused".to_owned(), |_| {
                    log::warn!("Moonraker refuses the address {} (allowed_hosts)", endpoint.display());
                });
                SessionEnd::AddressRefused
            }
            Err(OpenError::Failed(failure)) => {
                report_once(&mut reported_failure, failure, |failure| {
                    log::info!("cannot connect to {}: {failure}", endpoint.websocket_url());
                });
                SessionEnd::ConnectionLost
            }
        };
        watches.pictures.disconnect();
        let retry = match end {
            SessionEnd::Shutdown => return,
            SessionEnd::SwitchTo(next) => Retry::SwitchTo(next),
            SessionEnd::ConnectionLost => {
                publish_connection(&outputs, &endpoint, ConnectionState::Disconnected);
                wait_for_retry(
                    retry_delay.take(),
                    &mut requests,
                    &outputs,
                    &endpoint,
                    &credentials,
                    &mut watches.pictures,
                )
                .await
            }
            SessionEnd::AddressRefused => {
                publish_connection(&outputs, &endpoint, ConnectionState::AddressRefused);
                wait_for_retry(
                    retry_delay.take(),
                    &mut requests,
                    &outputs,
                    &endpoint,
                    &credentials,
                    &mut watches.pictures,
                )
                .await
            }
            SessionEnd::Untrusted(certificate) => {
                publish_untrusted(&outputs, &endpoint, certificate);
                wait_for_trust(&mut requests, &outputs, &endpoint, &credentials, &mut watches.pictures).await
            }
        };
        match retry {
            Retry::Same => {}
            Retry::SwitchTo(next) => {
                if next != endpoint {
                    watches.start_over(archive_of(&next));
                    retry_delay.reset();
                }
                endpoint = next;
            }
            Retry::Shutdown => return,
        }
    }
}

/// Logs a failure of connecting only when it differs from the one logged last; a printer that stays off would
/// otherwise fill the log (an SD card) with the same failure on every retry.
fn report_once(reported: &mut Option<String>, failure: String, log: impl FnOnce(&str)) {
    if reported.as_deref() != Some(failure.as_str()) {
        log(&failure);
        *reported = Some(failure);
    }
}

/// Where tasks that wait for an answer hand it back to the session loop.
struct Answers {
    wled: mpsc::UnboundedSender<Vec<WledStrip>>,
    runs: mpsc::UnboundedSender<RunAnswer>,
}

/// The session loop's ends of [`Answers`].
struct AnswerQueues {
    wled: mpsc::UnboundedReceiver<Vec<WledStrip>>,
    runs: mpsc::UnboundedReceiver<RunAnswer>,
}

/// An open connection with the HTTP client of the same trust.
struct Opened {
    connection: Connection,
    http: reqwest::Client,
    trusted_certificate: Option<CertificateFingerprint>,
}

enum OpenError {
    /// Neither the system nor the user trusts the certificate of this `https://` address.
    Untrusted(UntrustedCertificate),
    /// The upgrade to a WebSocket got a 403: `allowed_hosts` does not list the host of this address
    /// (`authorization.py`, `authenticate_request`).
    AddressRefused,
    Failed(String),
}

/// Opens the WebSocket and the HTTP client, both with the certificate the user trusted for this address.
async fn open(
    endpoint: &Endpoint,
    credentials: &CredentialStore,
) -> Result<(Opened, mpsc::UnboundedReceiver<Notification>), OpenError> {
    let tls = Tls::new(credentials.trusted_certificate(endpoint));
    let http = tls.http_client().map_err(|error| OpenError::Failed(format!("HTTP client: {error}")))?;
    match Connection::open(&endpoint.websocket_url(), &tls).await {
        Ok((connection, notifications)) => {
            let trusted_certificate = tls.trusted().filter(|_| endpoint.is_secure());
            Ok((Opened { connection, http, trusted_certificate }, notifications))
        }
        Err(tungstenite::Error::Http(response)) if response.status() == tungstenite::http::StatusCode::FORBIDDEN => {
            Err(OpenError::AddressRefused)
        }
        Err(error) => {
            Err(tls.take_rejected().map_or_else(|| OpenError::Failed(error.to_string()), OpenError::Untrusted))
        }
    }
}

fn publish_connection(outputs: &Outputs, endpoint: &Endpoint, connection: ConnectionState) {
    outputs.snapshot.send_replace(Snapshot { endpoint: endpoint.display(), connection, ..Snapshot::default() });
}

fn publish_untrusted(outputs: &Outputs, endpoint: &Endpoint, certificate: UntrustedCertificate) {
    outputs.snapshot.send_replace(Snapshot {
        endpoint: endpoint.display(),
        connection: ConnectionState::UntrustedCertificate,
        untrusted_certificate: Some(certificate),
        ..Snapshot::default()
    });
}

enum Retry {
    Same,
    SwitchTo(Endpoint),
    Shutdown,
}

/// Waits before the next connection attempt; commands fail immediately during this time.
async fn wait_for_retry(
    delay: Duration,
    requests: &mut mpsc::UnboundedReceiver<Request>,
    outputs: &Outputs,
    endpoint: &Endpoint,
    credentials: &CredentialStore,
    pictures: &mut PictureFeed,
) -> Retry {
    let delay = tokio::time::sleep(delay);
    tokio::pin!(delay);
    loop {
        tokio::select! {
            () = &mut delay => return Retry::Same,
            request = requests.recv() => {
                let retry = answer_offline(request, outputs, endpoint, credentials, pictures);
                if let Some(retry) = retry {
                    return retry;
                }
            }
        }
    }
}

/// Waits until the user trusts the certificate or picks another address; trying again alone would fail the same way.
async fn wait_for_trust(
    requests: &mut mpsc::UnboundedReceiver<Request>,
    outputs: &Outputs,
    endpoint: &Endpoint,
    credentials: &CredentialStore,
    pictures: &mut PictureFeed,
) -> Retry {
    loop {
        if let Some(retry) = answer_offline(requests.recv().await, outputs, endpoint, credentials, pictures) {
            return retry;
        }
    }
}

/// Answers a request while there is no connection; `Some` ends the wait.
fn answer_offline(
    request: Option<Request>,
    outputs: &Outputs,
    endpoint: &Endpoint,
    credentials: &CredentialStore,
    pictures: &mut PictureFeed,
) -> Option<Retry> {
    let Some(request) = request else { return Some(Retry::Shutdown) };
    match request {
        Request::Connect(endpoint) => return Some(Retry::SwitchTo(endpoint)),
        Request::Reconnect => return Some(Retry::Same),
        Request::TrustCertificate(fingerprint) => {
            trust_certificate(credentials, endpoint, fingerprint);
            return Some(Retry::Same);
        }
        Request::Command(command) => outputs.event(Event::CommandFailed { command, error: CommandError::NotConnected }),
        Request::LogIn { .. } => outputs.event(Event::LoginFailed("not connected to Moonraker".to_owned())),
        // Moonraker is not reachable to end the login there; the display forgets it anyway.
        Request::LogOut => forget_credential(credentials, endpoint),
        Request::PrintPicture(order) => pictures.order(order),
        Request::Query(_) => {}
    }
    None
}

fn trust_certificate(credentials: &CredentialStore, endpoint: &Endpoint, fingerprint: CertificateFingerprint) {
    log::info!("trusting certificate {fingerprint} of {}", endpoint.display());
    if let Err(error) = credentials.trust_certificate(endpoint, fingerprint) {
        log::warn!("cannot store the trusted certificate of {}: {error}", endpoint.display());
    }
}

fn remember_credential(credentials: &CredentialStore, endpoint: &Endpoint, credential: Option<Credential>) {
    if let Err(error) = credentials.store(endpoint, credential) {
        log::warn!("cannot store the access to {}: {error}", endpoint.display());
    }
}

fn forget_credential(credentials: &CredentialStore, endpoint: &Endpoint) {
    remember_credential(credentials, endpoint, None);
}

/// What the display tells Moonraker about itself in `server.connection.identify`.
fn identity() -> Value {
    json!({
        "client_name": CLIENT_NAME,
        "version": crate::VERSION,
        "type": "display",
        "url": env!("CARGO_PKG_REPOSITORY"),
    })
}

pub(crate) enum Introduction {
    Done(Access),
    /// Moonraker refused the stored access and then the connection itself; a new one may still be trusted.
    Reopen,
}

/// Introduces this display on a fresh connection with the stored access of the address, and says what access it got.
/// A stored login presents a fresh token; a stored access Moonraker refuses is dropped for this connection.
pub(crate) async fn introduce(
    connection: &Connection,
    credentials: &CredentialStore,
    endpoint: &Endpoint,
) -> Result<Introduction, AccessError> {
    let (access, credential) = match credentials.credential(endpoint) {
        None => (Access::Open, None),
        Some(Credential::ApiKey { api_key }) => (Access::ApiKey, Some(("api_key", api_key))),
        Some(Credential::Login { username, refresh_token }) => {
            match access::refresh(connection, &refresh_token).await {
                Ok(token) => (Access::User(username), Some(("access_token", token))),
                Err(AccessError::Refused(message)) => {
                    log::info!("the stored login is no longer valid: {message}");
                    (Access::Open, None)
                }
                // Only a lost connection ends the handshake; any other failure of the refresh (another error code,
                // an unreadable answer) must not keep the display from connecting. The login stays stored.
                Err(error @ AccessError::Call(CallError::Closed | CallError::TimedOut)) => return Err(error),
                Err(error) => {
                    log::warn!("cannot refresh the stored login, connecting without it: {error}");
                    (Access::Open, None)
                }
            }
        }
    };
    let presented = credential.as_ref().map(|(field, value)| (*field, value.as_str()));
    match access::identify(connection, identity(), presented).await {
        Ok(()) => Ok(Introduction::Done(access)),
        // A wrong key is refused even where Moonraker would trust this machine.
        Err(AccessError::Refused(message)) if presented.is_some() => {
            log::warn!("Moonraker refused the stored access of this display: {message}");
            match access::identify(connection, identity(), None).await {
                Ok(()) => Ok(Introduction::Done(Access::Open)),
                Err(error) if compat::moonraker::wrong_key_may_have_cost_the_trust(&error) => Ok(Introduction::Reopen),
                Err(error) => Err(error),
            }
        }
        Err(error) => Err(error),
    }
}

/// Introduces this display on the new connection after [`Introduction::Reopen`], without the stored access.
pub(crate) async fn introduce_without_access(connection: &Connection) -> Result<Access, AccessError> {
    access::identify(connection, identity(), None).await?;
    Ok(Access::Open)
}

pub(super) struct Session<'a> {
    pub(super) connection: Connection,
    pub(super) http: reqwest::Client,
    pub(super) endpoint: Endpoint,
    /// The certificate the user trusted for this address, for the settings.
    pub(super) trusted_certificate: Option<CertificateFingerprint>,
    pub(super) credentials: &'a CredentialStore,
    pub(super) access: Access,
    pub(super) outputs: &'a Outputs,
    pub(super) store: ObjectStore,
    pub(super) sources: Sources,
    /// From `server.info`, known before Klipper is ready; part of [`Sources`] once subscribed.
    pub(super) components: ServerComponents,
    pub(super) klippy_ready: bool,
    /// The Klippy state the log last noted.
    pub(super) logged_klippy: Option<KlippyState>,
    pub(super) logged_moonraker: bool,
    pub(super) job_filename: String,
    pub(super) job_state: PrintState,
    /// Targets sent but not yet reported back; the snapshot shows them.
    pub(super) pending_targets: PendingTargets,
    /// Moves sent but not yet reported back; the next move starts from there.
    pub(super) pending_moves: PendingMoves,
    /// What each fan's tachometer has measured since Klipper started; the snapshot marks the stalled ones.
    pub(super) fan_watch: FanWatch,
    /// Happy Hare's pause timers as last published, converted once to this machine's clock.
    pub(super) pause_timers: PauseTimers,
    pub(super) watches: &'a mut PrintWatches,
    /// The spools the lanes keep (gates, tool macros) at the last look; `None` until Spoolman was asked once.
    pub(super) spoolman_lane_spools: Option<Vec<u32>>,
    /// Limits the metadata in flight, so a long file list does not flood Moonraker.
    pub(super) file_details: Arc<Semaphore>,
    /// The same for the thumbnails; of their own, so that slow ones do not hold up the metadata of other files.
    pub(super) thumbnails: Arc<Semaphore>,
    /// The queries in flight; their answers end with the session.
    pub(super) queries: SessionQueries,
    /// Moonraker's WLED strips; part of the snapshot's lights.
    pub(super) wled: Vec<WledStrip>,
    /// The answers of the commands to a WLED strip, which carry its new state.
    pub(super) wled_answers: mpsc::UnboundedSender<Vec<WledStrip>>,
    /// The answers of macro runs; the loop ends a run only after the responses that came before its answer.
    pub(super) run_answers: mpsc::UnboundedSender<RunAnswer>,
    /// Writes the flow of the print to a file of its own, when the setting asks for it.
    flow: FlowRecorder,
    /// Set once the session ends because another printer was chosen or the service stops: the commands still waiting
    /// for an answer then fail with a closed connection, which is no news for the printer chosen next.
    pub(super) left_on_purpose: Arc<AtomicBool>,
}

/// What the session learns about a print over time and must keep across reconnects to the same printer: the height a
/// paused print reached (the floor of the live pad, which Klipper reports nowhere), the last job and the picture.
pub(super) struct PrintWatches {
    height: HeightWatch,
    job: JobWatch,
    pub(super) pictures: PictureFeed,
}

impl PrintWatches {
    fn new(pictures: PictureFeed) -> Self {
        Self { height: HeightWatch::default(), job: JobWatch::default(), pictures }
    }

    /// For another printer.
    fn start_over(&mut self, archive: Option<PrinterArchive>) {
        self.height = HeightWatch::default();
        self.job = JobWatch::default();
        self.pictures.start_over(archive);
    }
}

impl<'a> Session<'a> {
    fn new(
        opened: Opened,
        endpoint: Endpoint,
        credentials: &'a CredentialStore,
        outputs: &'a Outputs,
        watches: &'a mut PrintWatches,
        answers: Answers,
        recording: Option<FlowRecording>,
    ) -> Self {
        Self {
            connection: opened.connection,
            http: opened.http,
            endpoint,
            trusted_certificate: opened.trusted_certificate,
            credentials,
            access: Access::Open,
            outputs,
            store: ObjectStore::default(),
            sources: Sources::default(),
            components: ServerComponents::default(),
            klippy_ready: false,
            logged_klippy: None,
            logged_moonraker: false,
            job_filename: String::new(),
            job_state: PrintState::default(),
            pending_targets: PendingTargets::default(),
            pending_moves: PendingMoves::default(),
            fan_watch: FanWatch::default(),
            pause_timers: PauseTimers::default(),
            watches,
            spoolman_lane_spools: None,
            file_details: Arc::new(Semaphore::new(PARALLEL_FILE_DETAILS)),
            thumbnails: Arc::new(Semaphore::new(PARALLEL_FILE_DETAILS)),
            queries: SessionQueries::new(),
            wled: Vec::new(),
            wled_answers: answers.wled,
            run_answers: answers.runs,
            flow: FlowRecorder::new(recording),
            left_on_purpose: Arc::default(),
        }
    }

    async fn run(
        mut self,
        mut notifications: mpsc::UnboundedReceiver<Notification>,
        mut answers: AnswerQueues,
        requests: &mut mpsc::UnboundedReceiver<Request>,
        reported_failure: &mut Option<String>,
        retry_delay: &mut RetryDelay,
        emergency: &EmergencyLine,
    ) -> SessionEnd {
        let handshake_failed = |reported: &mut Option<String>, error: String| {
            report_once(reported, error, |error| log::warn!("Moonraker handshake failed: {error}"));
            SessionEnd::ConnectionLost
        };
        let introduced = match introduce(&self.connection, self.credentials, &self.endpoint).await {
            Ok(Introduction::Done(access)) => Ok(access),
            Ok(Introduction::Reopen) => {
                let Ok((opened, new_notifications)) = open(&self.endpoint, self.credentials).await else {
                    return handshake_failed(reported_failure, "cannot connect again without the access".to_owned());
                };
                self.connection = opened.connection;
                notifications = new_notifications;
                introduce_without_access(&self.connection).await
            }
            Err(error) => Err(error),
        };
        match introduced {
            Ok(access) => self.access = access,
            Err(AccessError::Refused(message)) => {
                log::info!("Moonraker wants a login: {message}");
                if let Some(end) = self.wait_for_login(&mut notifications, requests).await {
                    return end;
                }
            }
            Err(error) => return handshake_failed(reported_failure, error.to_string()),
        }
        // Once Moonraker lets this connection in; closed again when this returns, whichever way the session ends.
        let _emergency_line = emergency.open(&self.connection);
        if let Err(error) = self.refresh_klippy().await {
            return handshake_failed(reported_failure, error.to_string());
        }
        *reported_failure = None;
        retry_delay.reset();
        log::info!("connected to {}", self.endpoint.websocket_url());
        self.publish();
        // The host's updates and power devices do not need Klipper; the System tabs show them, also on reconnects.
        self.answer(Query::Updates);
        self.answer(Query::PowerDevices);
        // A macro prompt may be open already: the console history tells (`prompt::PromptTracker::from_history`).
        self.answer(Query::ConsoleHistory);
        let mut klippy_poll = tokio::time::interval(KLIPPY_POLL_INTERVAL);
        let mut spoolman_poll = tokio::time::interval(SPOOLMAN_POLL_INTERVAL);
        let mut wled_poll = tokio::time::interval(WLED_POLL_INTERVAL);
        let mut access_check = tokio::time::interval(ACCESS_CHECK_INTERVAL);
        loop {
            tokio::select! {
                notification = notifications.recv() => match notification {
                    Some(notification) => self.handle_notification(notification).await,
                    None => return SessionEnd::ConnectionLost,
                },
                request = requests.recv() => match request {
                    None => return self.leave(SessionEnd::Shutdown),
                    Some(Request::Connect(endpoint)) if endpoint != self.endpoint => {
                        return self.leave(SessionEnd::SwitchTo(endpoint));
                    }
                    Some(Request::Connect(_)) => {}
                    Some(Request::Reconnect) => return SessionEnd::SwitchTo(self.endpoint.clone()),
                    Some(Request::Command(command)) => self.execute(command),
                    Some(Request::Query(Query::ChangerCalibration)) => self.refresh_changer_calibration().await,
                    Some(Request::Query(query)) => self.answer(query),
                    Some(Request::PrintPicture(order)) => self.watches.pictures.order(order),
                    Some(Request::LogIn { .. }) => log::debug!("login ignored: Moonraker already answers"),
                    Some(Request::LogOut) => return self.log_out().await,
                    Some(Request::TrustCertificate(_)) => log::debug!("trust ignored: the certificate was accepted"),
                },
                _ = access_check.tick(), if self.access.is_authorized() => {
                    if !self.still_authorized().await {
                        log::info!("Moonraker withdrew the authorization of this display");
                        return SessionEnd::SwitchTo(self.endpoint.clone());
                    }
                }
                _ = spoolman_poll.tick(), if self.klippy_ready && self.components.spoolman => {
                    self.answer(Query::Spoolman);
                }
                Some(strips) = answers.wled.recv() => self.update_wled(strips),
                Some(answer) = answers.runs.recv() => self.end_macro_run(answer, &mut notifications).await,
                _ = wled_poll.tick(), if self.klippy_ready && !self.wled.is_empty() => {
                    self.poll_wled();
                }
                _ = klippy_poll.tick(), if !self.klippy_ready => {
                    if let Err(error) = self.refresh_klippy().await {
                        log::debug!("klippy not ready yet: {error}");
                    }
                }
            }
        }
    }

    /// Ends the session on purpose: see [`Session::left_on_purpose`].
    fn leave(&self, end: SessionEnd) -> SessionEnd {
        self.left_on_purpose.store(true, Ordering::SeqCst);
        end
    }

    /// The answer of a macro run, after the responses that came before it: the connection hands responses to the
    /// session's queue before it hands the answer to the waiting task, so they are all queued when this runs.
    async fn end_macro_run(
        &mut self,
        mut answer: RunAnswer,
        notifications: &mut mpsc::UnboundedReceiver<Notification>,
    ) {
        while let Ok(notification) = notifications.try_recv() {
            self.handle_notification(notification).await;
        }
        if let Some(query) = answer.status_query.take() {
            match self.connection.call("printer.objects.query", Some(query)).await {
                Ok(result) => {
                    let status = command_status::answered_status(&result);
                    self.store_saved_values(&status);
                    answer.status = Some(status);
                }
                Err(error) => log::warn!("status after a setup script: query failed: {error}"),
            }
        }
        self.outputs.event(answer.into_event());
    }

    /// Asks for the values Happy Hare saved, if the printer has them.
    async fn refresh_changer_calibration(&mut self) {
        if !self.klippy_ready || self.store.object("mmu").is_none() {
            return;
        }
        match self.connection.call("printer.objects.query", Some(happy_hare::saved_values_query())).await {
            Ok(result) => self.store_saved_values(&command_status::answered_status(&result)),
            Err(error) => log::warn!("saved calibration of the filament changer: query failed: {error}"),
        }
    }

    fn store_saved_values(&mut self, status: &Value) {
        if let Some(saved) = happy_hare::saved_values_of(status) {
            self.store.merge(&saved);
            self.publish();
        }
    }

    /// Moonraker wants a login: answers the requests until one succeeds (`None`), or says how the session ends.
    async fn wait_for_login(
        &mut self,
        notifications: &mut mpsc::UnboundedReceiver<Notification>,
        requests: &mut mpsc::UnboundedReceiver<Request>,
    ) -> Option<SessionEnd> {
        publish_connection(self.outputs, &self.endpoint, ConnectionState::LoginRequired);
        let reason = access::refusal_reason(self.http.clone(), self.endpoint.clone());
        tokio::pin!(reason);
        let mut reason_pending = true;
        loop {
            tokio::select! {
                reason = &mut reason, if reason_pending => {
                    reason_pending = false;
                    if let Some(reason) = reason {
                        log::info!("Moonraker does not trust this display: {reason}");
                        self.outputs.snapshot.send_modify(|snapshot| snapshot.login_reason = Some(reason));
                    }
                }
                // An unauthorized connection gets no notifications; this only notices its end.
                notification = notifications.recv() => if notification.is_none() {
                    return Some(SessionEnd::ConnectionLost);
                },
                request = requests.recv() => match request {
                    None => return Some(SessionEnd::Shutdown),
                    Some(Request::Connect(endpoint)) if endpoint != self.endpoint => {
                        return Some(SessionEnd::SwitchTo(endpoint));
                    }
                    Some(Request::Reconnect) => return Some(SessionEnd::SwitchTo(self.endpoint.clone())),
                    Some(Request::LogIn { username, password }) => match self.log_in(&username, &password).await {
                        Ok(()) => return None,
                        Err(AccessError::Call(error)) => {
                            log::warn!("login failed: {error}");
                            return Some(SessionEnd::ConnectionLost);
                        }
                        Err(error) => self.outputs.event(Event::LoginFailed(error.to_string())),
                    },
                    Some(Request::Command(command)) => self.outputs.event(Event::CommandFailed {
                        command,
                        error: CommandError::LoginRequired,
                    }),
                    Some(Request::LogOut) => forget_credential(self.credentials, &self.endpoint),
                    Some(Request::PrintPicture(order)) => self.watches.pictures.order(order),
                    Some(Request::Connect(_) | Request::Query(_) | Request::TrustCertificate(_)) => {}
                },
            }
        }
    }

    /// Logs in on this connection and keeps the refresh token for the next ones.
    async fn log_in(&mut self, username: &str, password: &str) -> Result<(), AccessError> {
        let login = access::log_in(&self.connection, username, password).await?;
        let credential = Credential::Login { username: login.username.clone(), refresh_token: login.refresh_token };
        remember_credential(self.credentials, &self.endpoint, Some(credential));
        access::identify(&self.connection, identity(), Some(("access_token", &login.token))).await?;
        log::info!("logged in at Moonraker");
        log::debug!("logged in as {}", login.username);
        self.access = Access::User(login.username);
        Ok(())
    }

    /// Ends the login at Moonraker (an API key stays valid there), forgets the credential and connects again
    /// without it.
    async fn log_out(&mut self) -> SessionEnd {
        if let Access::User(_) = &self.access {
            match access::log_out(&self.connection).await {
                Ok(()) => log::info!("logged out at Moonraker"),
                Err(error) => log::info!("logout at Moonraker failed: {error}"),
            }
        }
        forget_credential(self.credentials, &self.endpoint);
        SessionEnd::SwitchTo(self.endpoint.clone())
    }

    /// False once Moonraker refuses a request that needs authorization; other failures leave that open.
    async fn still_authorized(&self) -> bool {
        let answer = self.connection.call("server.info", None).await;
        !matches!(answer.map_err(AccessError::from), Err(AccessError::Refused(_)))
    }

    async fn refresh_klippy(&mut self) -> Result<(), CallError> {
        let info = server_info::parse_server_info(&self.connection.call("server.info", None).await?);
        // Asked every few seconds while Klipper is not ready (e.g. its power supply is off): logged once per connection.
        if !self.logged_moonraker {
            log_fact("Moonraker", &info.moonraker_version);
            self.logged_moonraker = true;
        }
        self.components = ServerComponents::from_names(info.components.iter().map(String::as_str));
        let state =
            if info.klippy_connected { KlippyState::parse(&info.klippy_state) } else { KlippyState::Disconnected };
        if state == KlippyState::Ready {
            self.subscribe().await?;
        } else {
            self.mark_klippy(state, "").await;
        }
        Ok(())
    }

    /// Detects the sources and subscribes to their objects.
    async fn subscribe(&mut self) -> Result<(), CallError> {
        let listing = self.connection.call("printer.objects.list", None).await?;
        let available: Vec<String> = listing
            .get("objects")
            .and_then(Value::as_array)
            .map_or_default(|names| names.iter().filter_map(Value::as_str).map(str::to_owned).collect());
        let mut sources = Sources::detect(&available, self.components.clone());
        let heaters = self.connection.call("printer.objects.query", Some(Sources::heaters_query())).await?;
        sources.apply_heaters(heaters.pointer("/status/heaters"));
        let parameters = sources.subscription(&available);
        // By far the longest answer (Klipper's whole configuration); that Klippy answers, the calls before have shown.
        let patient = self.connection.waiting_up_to(QUERY_TIMEOUT);
        let result = patient.call("printer.objects.subscribe", Some(parameters)).await?;
        sources.apply_settings(result.pointer("/status/configfile/settings"));
        sources.apply_config(result.pointer("/status/configfile/config"));
        self.log_detected(&sources, &result).await;
        self.wled = self.fetch_wled().await;
        sources.wled_strips = self.wled.iter().map(WledStrip::object).collect();
        if let Some(help) = self.fetch_help().await {
            sources.apply_help(&help);
        }
        self.sources = sources;
        self.store.replace_subscribed(&result);
        log_fact("Changers", &PrinterStatus::from_store(&self.store).changer_systems());
        // After a restart the configuration or the hardware may have changed: what was learned about the fans is gone.
        self.fan_watch = FanWatch::default();
        self.klippy_ready = true;
        self.watches.pictures.connect(self.file_access());
        self.publish();
        // The print page offers the newest files while there is no job.
        self.answer(Query::Files);
        self.answer(Query::PrintHistory);
        Ok(())
    }

    pub(super) fn downloads(&self) -> Downloads {
        Downloads {
            connection: self.connection.waiting_up_to(QUERY_TIMEOUT),
            http: self.http.clone(),
            endpoint: self.endpoint.clone(),
            is_authorized: self.access.is_authorized(),
        }
    }

    pub(super) fn file_access(&self) -> FileAccess {
        let filament_diameter = self.sources.klipper.filament_diameter.unwrap_or(USUAL_FILAMENT_DIAMETER);
        FileAccess { downloads: self.downloads(), filament_diameter: filament_diameter as f32 }
    }

    /// Notes the versions and the detected sources for the log, which a bug report needs.
    async fn log_detected(&self, sources: &Sources, subscription: &Value) {
        let klipper = self.connection.call("printer.info", None).await.ok();
        let version = |value: Option<&Value>, key: &str| {
            value.and_then(|value| value.get(key)).and_then(Value::as_str).unwrap_or_default().to_owned()
        };
        log_fact("Klipper", &version(klipper.as_ref(), "software_version"));
        let machine = subscription.pointer("/status/mmu_machine");
        log_fact("Happy Hare", &version(machine, "happy_hare_version"));
        log_fact("Detected", &sources.summary());
    }

    /// Klipper's command list; `None` when it cannot be asked.
    async fn fetch_help(&self) -> Option<Value> {
        self.connection.call("printer.gcode.help", None).await.ok()
    }

    /// Moonraker's WLED strips; none without its `wled` component or when it cannot be asked.
    async fn fetch_wled(&self) -> Vec<WledStrip> {
        if !self.components.wled {
            return Vec::new();
        }
        fetch_wled_strips(&self.connection).await
    }

    /// Asks for the strips in a task, so a slow answer does not hold up the loop; the answer arrives like that of a
    /// command to a strip.
    fn poll_wled(&self) {
        let connection = self.connection.clone();
        let answers = self.wled_answers.clone();
        tokio::spawn(async move {
            let strips = fetch_wled_strips(&connection).await;
            let _ = answers.send(strips);
        });
    }

    /// Takes the state of known strips; the strips themselves only change with Moonraker's configuration, which
    /// ends the connection.
    fn update_wled(&mut self, strips: Vec<WledStrip>) {
        let mut changed = false;
        for strip in strips {
            if let Some(known) = self.wled.iter_mut().find(|known| known.name == strip.name) {
                changed |= *known != strip;
                *known = strip;
            }
        }
        if changed {
            self.publish();
        }
    }

    /// Sets the Klippy state without a subscription, e.g. on shutdown or while Klipper starts.
    async fn mark_klippy(&mut self, state: KlippyState, message: &str) {
        self.klippy_ready = false;
        if state == KlippyState::Disconnected {
            self.store.clear();
        }
        // Without Klippy Moonraker has no `printer.info` (it answers "Method not found").
        let message = if message.is_empty() && state != KlippyState::Disconnected {
            self.klippy_message().await
        } else {
            message.to_owned()
        };
        self.store.merge(&json!({ "webhooks": { "state": state.as_str(), "state_message": message } }));
        self.publish();
    }

    /// Asks for what the status update of an older project version leaves stale; see [`compat::extra_queries_after`].
    async fn query_what_the_update_left_stale(&mut self, changes: &Value) {
        for parameters in compat::extra_queries_after(&self.store, changes) {
            match self.connection.call("printer.objects.query", Some(parameters)).await {
                Ok(result) => self.store.merge(result.get("status").unwrap_or(&Value::Null)),
                Err(error) => log::warn!("compat query failed: {error}"),
            }
        }
    }

    /// Hands a status update to the flow recording; at the start of a print, first asks for what its header needs.
    async fn record_flow(&mut self, changes: &Value) {
        if !self.flow.enabled() {
            return;
        }
        let status = PrinterStatus::from_store(&self.store);
        self.flow.observe(&self.store, &status, changes, unix_millis());
        if self.flow.wants_facts() {
            let facts = self.flow_header_facts(&status.job.filename).await;
            self.flow.begin(&self.store, &facts, unix_millis());
        }
    }

    /// Moonraker's job (the newest in the history, which Moonraker adds when the print starts), the file's metadata
    /// and the spools of the gates; what Moonraker does not answer stays empty.
    async fn flow_header_facts(&self, filename: &str) -> HeaderFacts {
        let mut facts = HeaderFacts::default();
        let history = self.connection.call("server.history.list", Some(json!({ "limit": 1 }))).await;
        facts.job_id =
            history.ok().and_then(|list| list.pointer("/jobs/0/job_id").and_then(Value::as_str).map(str::to_owned));
        let call = files::metadata_call(filename);
        if let Ok(result) = self.connection.call(call.method, call.params).await {
            facts.metadata = serde_json::from_value(result).ok();
        }
        if self.components.update_manager && self.store.object("mmu").is_some() {
            let call = update_manager::status_call();
            if let Ok(result) = self.connection.call(call.method, call.params).await {
                facts.happy_hare_version = update_manager::parse_update_status(&result)
                    .into_iter()
                    .find(|update| update.name == HAPPY_HARE_UPDATE_NAME)
                    .map(|update| update.version);
            }
        }
        let spool_ids: Vec<u32> =
            self.store.object("mmu").and_then(|mmu| mmu.get("gate_spool_id")).and_then(Value::as_array).map_or_default(
                |ids| ids.iter().filter_map(Value::as_u64).filter_map(|id| u32::try_from(id).ok()).collect(),
            );
        if self.components.spoolman
            && !spool_ids.is_empty()
            && let Ok(state) = spoolman::fetch_state(&self.connection, &spool_ids).await
        {
            facts.spools = state.spools;
        }
        facts
    }

    /// Klipper reports the reason for errors and shutdown via `printer.info`.
    async fn klippy_message(&self) -> String {
        match self.connection.call("printer.info", None).await {
            Ok(info) => info.get("state_message").and_then(Value::as_str).unwrap_or_default().trim().to_owned(),
            Err(_) => String::new(),
        }
    }

    async fn handle_notification(&mut self, notification: Notification) {
        trail::notification(&notification.method, &notification.params);
        match notification.method.as_str() {
            "notify_status_update" => {
                if let Some(changes) = notification.params.get(0) {
                    trail::status_changes(changes);
                    let eventtime = notification.params.get(1).and_then(Value::as_f64);
                    if !self.store.merge_update(changes, eventtime) {
                        log::debug!("status update older than the subscription ignored");
                        return;
                    }
                    self.query_what_the_update_left_stale(changes).await;
                    self.publish();
                    self.record_flow(changes).await;
                }
            }
            "notify_klippy_ready" => {
                // The poll in `refresh_klippy` already subscribed; Moonraker only drops subscriptions on disconnect.
                if self.klippy_ready {
                    log::debug!("klippy ready while already subscribed");
                    return;
                }
                if let Err(error) = self.subscribe().await {
                    log::warn!("subscription after klippy ready failed: {error}");
                }
            }
            "notify_klippy_shutdown" => self.mark_klippy(KlippyState::Shutdown, "").await,
            "notify_klippy_disconnected" => self.mark_klippy(KlippyState::Disconnected, "").await,
            "notify_gcode_response" => {
                if let Some(message) = notification.params.get(0).and_then(Value::as_str) {
                    trail::console_response(message);
                    self.outputs.event(Event::ConsoleLine(console_line(ConsoleKind::Response, message)));
                }
            }
            // Files added, removed or renamed, from here or another client.
            "notify_filelist_changed" => {
                self.answer(Query::Files);
                if files::is_gcode_change(&notification.params) {
                    self.watches.pictures.files_changed();
                }
            }
            "notify_power_changed" => self.answer(Query::PowerDevices),
            // Moonraker may record the end of a job after the state change was published.
            "notify_history_changed" => self.answer(Query::PrintHistory),
            "notify_active_spool_set" | "notify_spoolman_status_changed" => self.answer(Query::Spoolman),
            "notify_update_refreshed" => {
                for event in update_status_events(notification.params.get(0).unwrap_or(&Value::Null)) {
                    self.outputs.event(event);
                }
            }
            // The output of an update in progress, also one started by another client; the last one is `complete`.
            "notify_update_response" => {
                let complete = update_manager::is_response_complete(notification.params.get(0).unwrap_or(&Value::Null));
                self.outputs.event(Event::UpdateManagerBusy(!complete));
                if complete {
                    self.answer(Query::Updates);
                }
            }
            _ => {}
        }
    }

    /// The state with the heater targets and moves that were sent but not yet reported back, the fans that do not turn, the
    /// height of the layer being printed, since when the print is paused, the job Klipper forgot in a restart and Happy
    /// Hare's pause timers as first converted.
    pub(super) fn current_status(&mut self) -> PrinterStatus {
        let mut status = PrinterStatus::from_store(&self.store);
        let now = Instant::now();
        self.pending_targets.apply(&mut status.heaters, now);
        self.fan_watch.apply(&mut status.fans, now);
        self.watches.height.apply(&mut status.job, status.motion.gcode_position[2], now);
        self.pending_moves.apply(&mut status.motion, now);
        status.previous_job = self.watches.job.apply(&mut status.job, clock::unix_seconds()).map(Box::new);
        status.leds.extend(self.wled.iter().map(WledStrip::led));
        if let Some(mmu) = status.mmu.as_mut() {
            mmu.pause_timers = mmu.pause_timers.settled(&self.pause_timers);
            self.pause_timers = mmu.pause_timers;
        }
        status
    }

    /// Publishes the state, loads the print file's metadata when the job changes and the history when it has ended
    /// (when it ended and what it took).
    pub(super) fn publish(&mut self) {
        let status = self.current_status();
        if self.logged_klippy != Some(status.klippy_state) {
            self.logged_klippy = Some(status.klippy_state);
            log_klippy(status.klippy_state, &status.klippy_message);
        }
        if status.job.filename != self.job_filename {
            self.job_filename.clone_from(&status.job.filename);
            if !self.job_filename.is_empty() {
                self.answer(Query::FileDetails { filename: self.job_filename.clone() });
            }
        }
        if status.job.state != self.job_state {
            self.job_state = status.job.state;
            log::info!("print {}", self.job_state.as_str());
            if self.job_state.is_finished() {
                self.answer(Query::PrintHistory);
            }
        }
        // Until Klipper is ready the status may be empty, which is no news about the print.
        if self.klippy_ready {
            self.watches.pictures.follow(PrintMoment::of(&status));
        }
        let tree = MachineTree::build(&status);
        if self.components.spoolman {
            let lane_spools = tree.own_spool_ids();
            if self.spoolman_lane_spools.as_ref() != Some(&lane_spools) {
                self.spoolman_lane_spools = Some(lane_spools);
                self.answer(Query::Spoolman);
            }
        }
        self.outputs.snapshot.send_replace(Snapshot {
            endpoint: self.endpoint.display(),
            connection: ConnectionState::Connected,
            untrusted_certificate: None,
            trusted_certificate: self.trusted_certificate,
            access: self.access.clone(),
            login_reason: None,
            tree,
            status,
            sources: self.sources.clone(),
        });
    }
}

/// Klipper's state when it changes, with the reason Klipper gives for an error or a shutdown.
fn log_klippy(state: KlippyState, message: &str) {
    let message = message.trim();
    if message.is_empty() || state == KlippyState::Ready {
        log::info!("Klipper {}", state.as_str());
    } else {
        log::info!("Klipper {}: {message}", state.as_str());
    }
}

/// A fact about the printer for the log header; nothing when the printer did not report it.
fn log_fact(name: &str, value: &str) {
    if !value.is_empty() {
        log::info!(target: crate::HEADER_TARGET, "{name}: {value}");
    }
}

async fn fetch_wled_strips(connection: &Connection) -> Vec<WledStrip> {
    let call = wled::strips_call();
    match connection.call(call.method, call.params).await {
        Ok(result) => wled::parse_strip_list(&result),
        Err(error) => {
            log::info!("WLED strips unavailable: {error}");
            Vec::new()
        }
    }
}

/// In mm, where Klipper's configuration does not say it.
const USUAL_FILAMENT_DIAMETER: f64 = 1.75;

/// The section `[update_manager happy-hare]` of the installer (`installer/moonraker_update.txt`, v4.2.0 and v4.3.0).
const HAPPY_HARE_UPDATE_NAME: &str = "happy-hare";

/// Wall-clock time in milliseconds since 1970.
fn unix_millis() -> u64 {
    u64::try_from(clock::since_epoch().as_millis()).unwrap_or(0)
}
