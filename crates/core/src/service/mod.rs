//! Background service: keeps the connection to Moonraker, maintains the state and executes commands.
//!
//! The UI talks to the printer exclusively through [`PrinterService`]. State arrives as a
//! [`Snapshot`] over a `watch` channel, one-off results as [`Event`].

mod dispatch;
mod downloads;
mod flow_record;
mod print_picture;
mod queries;
mod retry;
mod session;
mod trail;

pub use flow_record::FlowRecording;
pub use print_picture::PictureArchive;
pub(crate) use session::{Introduction, introduce, introduce_without_access};

use crate::commands::{Command, CommandError};
use crate::credentials::CredentialStore;
use crate::domain::machine_tree::MachineTree;
use crate::domain::print_picture::{PictureOrder, PrintPicture};
pub use crate::moonraker::ConnectionState;
use crate::moonraker::{CallError, CertificateFingerprint, Connection, Endpoint, PendingCall, UntrustedCertificate};
use crate::settings::SavedPrinter;
use crate::sources::moonraker_server::files::{FileEntry, FileMetadata, ThumbnailImage};
use crate::sources::moonraker_server::gcode_store::ConsoleLine;
use crate::sources::moonraker_server::history::PrintHistory;
use crate::sources::moonraker_server::machine::HostInterface;
use crate::sources::moonraker_server::power::PowerDevice;
use crate::sources::moonraker_server::temperature_store::TemperatureSeries;
use crate::sources::moonraker_server::update_manager::UpdateInfo;
use crate::sources::spoolman::{Spool, SpoolmanState};
use crate::sources::{PrinterStatus, Sources};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tokio::sync::{mpsc, watch};

const KLIPPY_POLL_INTERVAL: Duration = Duration::from_secs(2);
/// Nobody awaits a query inline, so its answers may take long over a thin line; so may the one to the subscription.
const QUERY_TIMEOUT: Duration = Duration::from_mins(1);
/// Metadata, and apart from them thumbnails, fetched at the same time; the file list asks for up to 40 at once.
const PARALLEL_FILE_DETAILS: usize = 4;
/// Moonraker reports the active spool and the connection itself; the weights of the spools it does not, so they are read again now and then.
const SPOOLMAN_POLL_INTERVAL: Duration = Duration::from_mins(1);
/// Moonraker does not report WLED changes, and Mainsail or a macro may switch a strip too.
const WLED_POLL_INTERVAL: Duration = Duration::from_secs(5);
const CLIENT_NAME: &str = "sailhand";
/// A command whose answer takes longer is shown as running (busy indicator).
const LONG_COMMAND: Duration = Duration::from_secs(1);
/// Moonraker sends nothing more to a connection that lost its authorization (the same user logged out elsewhere),
/// not even the logout; so an authorized session asks now and then whether it still may.
const ACCESS_CHECK_INTERVAL: Duration = Duration::from_secs(30);
/// Ids of running commands; unique across reconnections, where answers of an old connection may still arrive.
static NEXT_COMMAND_ID: AtomicU64 = AtomicU64::new(0);

/// How the display got into Moonraker.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Access {
    /// Without credentials: Moonraker trusts this machine or has no authorization.
    #[default]
    Open,
    /// With the API key from the credentials file.
    ApiKey,
    /// As this user, logged in on the display.
    User(String),
}

impl Access {
    fn is_authorized(&self) -> bool {
        *self != Self::Open
    }
}

/// Current overall state for display.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Snapshot {
    pub endpoint: String,
    pub connection: ConnectionState,
    /// The refused certificate while the connection is [`ConnectionState::UntrustedCertificate`].
    pub untrusted_certificate: Option<UntrustedCertificate>,
    /// The certificate the user trusted for this `https://` address, while connected; none if the system's roots
    /// suffice or the address is `http://`.
    pub trusted_certificate: Option<CertificateFingerprint>,
    pub access: Access,
    /// While the connection is [`ConnectionState::LoginRequired`]: why Moonraker does not trust this display, in its
    /// own words; none if it says no more than "Unauthorized".
    pub login_reason: Option<String>,
    pub status: PrinterStatus,
    /// The machine from carriage to lane, built from `status` with every update.
    pub tree: MachineTree,
    /// What this printer has; detected again with every subscription.
    pub sources: Sources,
}

/// One-off requests for data that is not part of the running subscription.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Query {
    Files,
    /// Metadata and then the picture of a file: the own one if it is kept, else the slicer's thumbnail.
    FileDetails {
        filename: String,
    },
    /// The last completed print of each file and the newest job, from the Moonraker job history.
    PrintHistory,
    PowerDevices,
    Updates,
    ConsoleHistory,
    /// Network interfaces of the printer host.
    HostNetwork,
    /// The last minutes of every heater and sensor from Moonraker's temperature store.
    TemperatureHistory,
    /// Spoolman's state and the spools of the gates and the active spool; needs Moonraker's `spoolman` component.
    Spoolman,
    /// The most recently used spools of Spoolman, for the picker.
    SpoolList,
    /// What Happy Hare saved of its calibration, which no subscription reports; goes into the next snapshot.
    ChangerCalibration,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Files(Vec<FileEntry>),
    FileMetadata(Box<FileMetadata>),
    /// Moonraker has no metadata for the file; the list and the print page show what the file list tells.
    FileWithoutMetadata {
        filename: String,
    },
    PrintHistory(PrintHistory),
    Thumbnail {
        filename: String,
        image: ThumbnailImage,
        /// Drawn here: wider than high, with all of the part in the square in its middle.
        is_own: bool,
    },
    PowerDevices(Vec<PowerDevice>),
    Updates(Vec<UpdateInfo>),
    /// Moonraker's update manager looks for or installs updates (from here or another client).
    UpdateManagerBusy(bool),
    ConsoleHistory(Vec<ConsoleLine>),
    ConsoleLine(ConsoleLine),
    HostNetwork(Vec<HostInterface>),
    TemperatureHistory(HashMap<String, TemperatureSeries>),
    Spoolman(Box<SpoolmanState>),
    SpoolList(Vec<Spool>),
    /// A command changed a spool in Spoolman or the active spool; the state is out of date.
    SpoolmanChanged,
    CommandFailed {
        command: Command,
        error: CommandError,
    },
    /// A command sent from here waits longer than `LONG_COMMAND` for its answer (homing, leveling, an update, ...).
    CommandRunning {
        id: u64,
        command: Command,
        /// The first line of the G-code script the command runs, as the console shows it.
        script_line: Option<String>,
    },
    /// The command of an earlier `CommandRunning` has its answer, or failed.
    CommandFinished {
        id: u64,
    },
    /// A macro was sent from here (`Command::RunMacro`); the responses until `MacroRunEnded` came while it ran.
    MacroRunStarted {
        id: u64,
        script: String,
        /// Unix time in seconds when it was sent.
        time: f64,
    },
    /// The answer of a macro run came, after every response Klipper sent before it. `error` is why it failed.
    MacroRunEnded {
        id: u64,
        error: Option<String>,
        /// Unix time in seconds when the answer came.
        time: f64,
        /// The fields the script changed, asked for once it finished (see `command_status`); `None` for a script
        /// whose result is not in the status, after a failure, or if the question failed.
        status: Option<Value>,
    },
    /// Moonraker refused the login; Moonraker's reason.
    LoginFailed(String),
}

enum Request {
    Command(Command),
    Query(Query),
    /// `None`: no pictures wanted.
    PrintPicture(Option<PictureOrder>),
    Connect(Endpoint),
    /// A fresh connection to the same address, also while the current one seems alive.
    Reconnect,
    LogIn {
        username: String,
        password: String,
    },
    LogOut,
    TrustCertificate(CertificateFingerprint),
}

/// Handle for the UI; cheap to clone.
#[derive(Clone)]
pub struct PrinterService {
    requests: mpsc::UnboundedSender<Request>,
    emergency: EmergencyLine,
    runtime: tokio::runtime::Handle,
    events: mpsc::UnboundedSender<Event>,
    pictures: Option<PictureArchive>,
}

/// What the service writes on this machine; the default is nothing.
#[derive(Debug, Clone, Default)]
pub struct ServiceFiles {
    /// Records the flow of every print in a file of its own.
    pub recording: Option<FlowRecording>,
    /// Keeps the pictures drawn from the G-code.
    pub pictures: Option<PictureArchive>,
}

/// The connection of the session once Moonraker let it in, for the emergency stop: it goes on the wire at once
/// instead of queueing in the session loop, which may be waiting for an answer (up to `Connection::call`'s limit).
#[derive(Clone, Default)]
struct EmergencyLine(Arc<Mutex<Option<Connection>>>);

impl EmergencyLine {
    /// Holds `connection` until the returned guard is dropped, i.e. until the session ends.
    fn open(&self, connection: &Connection) -> OpenEmergencyLine {
        *self.lock() = Some(connection.clone());
        OpenEmergencyLine(self.clone())
    }

    /// Sends `printer.emergency_stop`; `None` without a session that Moonraker let in.
    fn stop(&self) -> Option<Result<PendingCall, CallError>> {
        let connection = self.lock().clone()?;
        let call = Command::EmergencyStop.to_call()?;
        Some(connection.start_call(call.method, call.params))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Option<Connection>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

struct OpenEmergencyLine(EmergencyLine);

impl Drop for OpenEmergencyLine {
    fn drop(&mut self) {
        *self.0.lock() = None;
    }
}

pub struct ServiceChannels {
    pub snapshots: watch::Receiver<Snapshot>,
    pub events: mpsc::UnboundedReceiver<Event>,
    /// The newest picture of the print; `None` while there is no own one.
    pub pictures: watch::Receiver<Option<PrintPicture>>,
}

impl PrinterService {
    /// Starts the service on the given Tokio runtime; `credentials` holds the access to Moonraker servers that do not
    /// trust this machine.
    pub fn start(
        runtime: &tokio::runtime::Handle,
        endpoint: Endpoint,
        credentials: CredentialStore,
    ) -> (Self, ServiceChannels) {
        Self::start_with_files(runtime, endpoint, credentials, ServiceFiles::default())
    }

    /// Like [`Self::start`], and writes `files`.
    pub fn start_with_files(
        runtime: &tokio::runtime::Handle,
        endpoint: Endpoint,
        credentials: CredentialStore,
        mut files: ServiceFiles,
    ) -> (Self, ServiceChannels) {
        if let Some(archive) = files.pictures.clone() {
            files.pictures.take_if(|archive| !archive.keeps_something());
            runtime.spawn_blocking(move || archive.tidy());
        }
        let pictures_kept = files.pictures.clone();
        let (requests, requests_rx) = mpsc::unbounded_channel();
        let (snapshot_tx, snapshots) = watch::channel(Snapshot { endpoint: endpoint.display(), ..Snapshot::default() });
        let (events_tx, events) = mpsc::unbounded_channel();
        let (pictures_tx, pictures) = watch::channel(None);
        let outputs = Outputs { snapshot: snapshot_tx, events: events_tx.clone(), pictures: pictures_tx };
        let emergency = EmergencyLine::default();
        runtime.spawn(session::run(endpoint, credentials, files, requests_rx, outputs, emergency.clone()));
        let service =
            Self { requests, emergency, runtime: runtime.clone(), events: events_tx, pictures: pictures_kept };
        (service, ServiceChannels { snapshots, events, pictures })
    }

    /// Sends a command to the session, which carries out one request after the other; the emergency stop goes to
    /// Moonraker directly, see [`EmergencyLine`].
    pub fn send(&self, command: Command) {
        if matches!(command, Command::EmergencyStop) && self.send_emergency_stop() {
            return;
        }
        let _ = self.requests.send(Request::Command(command));
    }

    /// False without a session that Moonraker let in; the session then reports why the command cannot go out.
    fn send_emergency_stop(&self) -> bool {
        let Some(sent) = self.emergency.stop() else { return false };
        log::info!("emergency stop sent");
        let events = self.events.clone();
        let report = move |error: CallError| {
            let error = dispatch::command_error(error);
            log::warn!("emergency stop failed: {error}");
            let _ = events.send(Event::CommandFailed { command: Command::EmergencyStop, error });
        };
        match sent {
            Ok(pending) => {
                self.runtime.spawn(async move {
                    if let Err(error) = pending.response().await {
                        report(error);
                    }
                });
            }
            Err(error) => report(error),
        }
        true
    }

    pub fn query(&self, query: Query) {
        let _ = self.requests.send(Request::Query(query));
    }

    /// What the print page wants to see of the print, drawn from its G-code; the pictures arrive in
    /// [`ServiceChannels::pictures`]. `None` stops the work at once: no request, no thread.
    pub fn set_print_picture(&self, order: Option<PictureOrder>) {
        let _ = self.requests.send(Request::PrintPicture(order));
    }

    /// Whether [`Query::FileDetails`] answers with an own picture where one is kept, or always with the slicer's.
    pub fn show_own_pictures(&self, are_shown: bool) {
        if let Some(archive) = &self.pictures {
            archive.show_portraits(are_shown);
        }
    }

    /// The saved printers have changed: what is kept of one that is no longer among them goes. Call it before connecting to
    /// a new one.
    pub fn know_printers(&self, printers: &[SavedPrinter]) {
        let Some(archive) = &self.pictures else { return };
        let gone = archive.know_printers(printers);
        if !gone.is_empty() {
            self.runtime.spawn_blocking(move || gone.iter().for_each(|folder| print_picture::clear(folder)));
        }
    }

    /// Reconnects, e.g. after the address was changed in the settings.
    pub fn connect_to(&self, endpoint: Endpoint) {
        let _ = self.requests.send(Request::Connect(endpoint));
    }

    /// Connects again to the same address at once, e.g. when an app returns from the background: the system may have
    /// frozen it, and the old connection would show stale values until the keepalive notices that it is gone.
    pub fn reconnect(&self) {
        let _ = self.requests.send(Request::Reconnect);
    }

    /// Logs in while the connection is [`ConnectionState::LoginRequired`]; only the refresh token is kept, the
    /// password goes to Moonraker alone. A refusal arrives as [`Event::LoginFailed`].
    pub fn log_in(&self, username: &str, password: &str) {
        let _ = self.requests.send(Request::LogIn { username: username.to_owned(), password: password.to_owned() });
    }

    /// Logs out at Moonraker, forgets the stored credential of this address and connects again without it.
    pub fn log_out(&self) {
        let _ = self.requests.send(Request::LogOut);
    }

    /// Trusts this certificate for the current address from now on and connects again; for
    /// [`ConnectionState::UntrustedCertificate`], after the user compared [`Snapshot::untrusted_certificate`].
    pub fn trust_certificate(&self, fingerprint: CertificateFingerprint) {
        let _ = self.requests.send(Request::TrustCertificate(fingerprint));
    }
}

enum SessionEnd {
    ConnectionLost,
    /// Only before a session: the TLS handshake refused the certificate.
    Untrusted(UntrustedCertificate),
    /// Only before a session: Moonraker does not answer under this address.
    AddressRefused,
    SwitchTo(Endpoint),
    Shutdown,
}

struct Outputs {
    snapshot: watch::Sender<Snapshot>,
    events: mpsc::UnboundedSender<Event>,
    pictures: watch::Sender<Option<PrintPicture>>,
}

impl Outputs {
    fn event(&self, event: Event) {
        let _ = self.events.send(event);
    }
}
