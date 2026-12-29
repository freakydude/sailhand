//! HTTP and WebSocket server that behaves like Moonraker.

use crate::access::AccessConfig;
use crate::backend::Backend;
use crate::downloads::{Download, DownloadDesk};
use crate::files::GcodeFile;
use crate::machine::MachineProfile;
use crate::session::{self, Session};
use crate::sliced_file::SlicedFile;
use crate::tls::{TlsIdentity, TlsListener};
use axum::Router;
use axum::body::{Body, Bytes, HttpBody};
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use futures_util::stream::{self, StreamExt};
use serde_json::json;
use std::collections::HashMap;
use std::io;
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tokio::net::TcpListener;

const SIMULATION_STEP: Duration = Duration::from_millis(100);
const CUT_AFTER: Duration = Duration::from_millis(20);

#[derive(Debug, Clone)]
pub struct ServerConfig {
    /// Speeds up heating and print progress; 1.0 means real time.
    pub time_scale: f64,
    pub status_interval: Duration,
    pub profile: MachineProfile,
    /// Wants a login like a Moonraker that does not trust the client; `None` trusts everyone.
    pub access: Option<AccessConfig>,
    /// Serves HTTPS and WSS with this certificate instead of plain HTTP.
    pub tls: Option<TlsIdentity>,
    /// Answers a download with the whole file also when a part was asked for (`Range`), like a proxy that drops it.
    pub ignore_ranges: bool,
    /// A real sliced file as `benchy.gcode`; it lives as long as the process, like the generated texts.
    pub benchy: Option<&'static SlicedFile>,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            time_scale: 1.0,
            status_interval: Duration::from_millis(250),
            profile: MachineProfile::default(),
            access: None,
            tls: None,
            ignore_ranges: false,
            benchy: None,
        }
    }
}

#[derive(Clone)]
struct AppState {
    backend: Arc<Backend>,
    status_interval: Duration,
    ignore_ranges: bool,
    desk: Arc<DownloadDesk>,
    next_connection_id: Arc<AtomicU64>,
}

pub async fn serve(listener: TcpListener, config: ServerConfig) -> io::Result<()> {
    Fake::new(config).serve(listener).await
}

/// A fake that a test acts on while it serves: clone it, serve one and keep the other.
#[derive(Clone)]
pub struct Fake {
    state: AppState,
    tls: Option<TlsIdentity>,
}

impl Fake {
    pub fn new(config: ServerConfig) -> Self {
        let backend = Backend::with_profile(config.time_scale, config.profile).with_access(config.access);
        if let Some(file) = config.benchy {
            backend.catalog().slice_benchy(file);
        }
        let state = AppState {
            backend: Arc::new(backend),
            status_interval: config.status_interval,
            ignore_ranges: config.ignore_ranges,
            desk: Arc::default(),
            next_connection_id: Arc::new(AtomicU64::new(1)),
        };
        Self { state, tls: config.tls }
    }

    pub async fn serve(self, listener: TcpListener) -> io::Result<()> {
        let simulation = tokio::spawn(simulate(Arc::clone(&self.state.backend)));
        let router = router(self.state);
        let result = match &self.tls {
            Some(identity) => axum::serve(TlsListener::new(listener, identity)?, router).await,
            None => axum::serve(listener, router).await,
        };
        simulation.abort();
        result
    }

    /// The requests for G-code files so far, without the thumbnails.
    pub fn downloads(&self) -> Vec<Download> {
        self.state.desk.downloads()
    }

    /// The next answer to such a request not yet covered by an earlier call breaks off after `bytes`; one that is
    /// shorter stays whole.
    pub fn cut_next_download(&self, bytes: usize) {
        self.state.desk.cut_next(bytes);
    }

    /// The same for the next thumbnail.
    pub fn cut_next_thumbnail(&self, bytes: usize) {
        self.state.desk.cut_next_thumbnail(bytes);
    }

    /// Uploads the file `path` again, now with the content of the demo file `like`. Like Moonraker it tells the clients
    /// once the metadata is there (`file_manager.py`, `InotifyObserver._finish_gcode_create_from_move`,
    /// `notify_filelist_changed`).
    pub fn rewrite_file(&self, path: &str, like: &str) {
        let mut item = self.state.backend.catalog().rewrite(path, like).expect("two demo files").list_entry();
        item["root"] = json!("gcodes");
        self.state.backend.notify("notify_filelist_changed", json!([{ "action": "create_file", "item": item }]));
    }
}

fn router(state: AppState) -> Router {
    Router::new()
        .route("/websocket", get(websocket))
        .route("/server/info", get(server_info))
        .route("/server/files/gcodes/{*path}", get(download))
        .with_state(state)
}

async fn simulate(backend: Arc<Backend>) {
    let mut ticker = tokio::time::interval(SIMULATION_STEP);
    let mut last_tick = Instant::now();
    loop {
        ticker.tick().await;
        let now = Instant::now();
        backend.advance_simulation(now - last_tick);
        last_tick = now;
    }
}

async fn websocket(headers: HeaderMap, upgrade: WebSocketUpgrade, State(state): State<AppState>) -> Response {
    let host = host(&headers).to_owned();
    if state.backend.access().forbids(&host) {
        return refused(StatusCode::FORBIDDEN, "Host is forbidden");
    }
    let connection_id = state.next_connection_id.fetch_add(1, Ordering::Relaxed);
    upgrade.on_upgrade(move |socket| run_session(socket, state, connection_id, host))
}

async fn run_session(mut socket: WebSocket, state: AppState, connection_id: u64, host: String) {
    let mut session = Session::new(connection_id).with_host(&host);
    let mut status_ticker = tokio::time::interval(state.status_interval);
    let mut notifications = state.backend.notifications();
    // Replies that wait for a dwell; the session keeps answering other requests meanwhile.
    let (delayed_tx, mut delayed) = tokio::sync::mpsc::unbounded_channel::<String>();

    loop {
        let outgoing: Vec<String> = tokio::select! {
            incoming = socket.recv() => match incoming {
                Some(Ok(Message::Text(text))) => {
                    let reply = session.handle_text(&state.backend, text.as_str());
                    // What the request made Klipper write goes out before its reply, as with Moonraker: Klipper sends
                    // both over one connection in order, Moonraker queues both in the client's one FIFO
                    // (`common.py` `queue_message`); a notification is queued before the result it preceded.
                    let mut outgoing = pending_notifications(&mut notifications, &session, &state.backend);
                    let lines = session.take_delayed_lines();
                    match (reply, session.take_reply_delay()) {
                        (Some(reply), Some(delay)) => {
                            let delayed_tx = delayed_tx.clone();
                            let backend = state.backend.clone();
                            tokio::spawn(async move {
                                tokio::time::sleep(delay).await;
                                lines.iter().for_each(|line| backend.respond(line));
                                let _ = delayed_tx.send(reply);
                            });
                        }
                        (reply, _) => outgoing.extend(reply),
                    }
                    outgoing
                }
                Some(Ok(Message::Close(_)) | Err(_)) | None => break,
                Some(Ok(_)) => Vec::new(),
            },
            Some(reply) = delayed.recv() => {
                let mut outgoing = pending_notifications(&mut notifications, &session, &state.backend);
                outgoing.push(reply);
                outgoing
            }
            _ = status_ticker.tick() => session.status_notification(&state.backend).into_iter().collect(),
            notification = notifications.recv() => match notification {
                Ok(message) => session.authorized(&state.backend).then_some(message).into_iter().collect(),
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => Vec::new(),
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            },
        };

        for message in outgoing {
            if socket.send(Message::Text(message.into())).await.is_err() {
                return;
            }
        }
    }
}

/// The notifications already broadcast and not yet sent to this client.
fn pending_notifications(
    notifications: &mut tokio::sync::broadcast::Receiver<String>,
    session: &Session,
    backend: &Backend,
) -> Vec<String> {
    let mut pending = Vec::new();
    loop {
        match notifications.try_recv() {
            Ok(message) if session.authorized(backend) => pending.push(message),
            Ok(_) | Err(tokio::sync::broadcast::error::TryRecvError::Lagged(_)) => {}
            Err(_) => return pending,
        }
    }
}

fn host(headers: &HeaderMap) -> &str {
    headers.get(header::HOST).and_then(|value| value.to_str().ok()).unwrap_or_default()
}

/// A refusal over HTTP as Moonraker writes it (`application.py`, `write_error`): the message is only the name of the
/// status, the reason stands at the end of the traceback (Tornado's `HTTPError.__str__`).
fn refused(status: StatusCode, reason: &str) -> Response {
    let name = status.canonical_reason().unwrap_or_default();
    let code = status.as_u16();
    let traceback =
        format!("Traceback (most recent call last):\ntornado.web.HTTPError: HTTP {code}: {name} ({reason})\n");
    let body = json!({ "error": { "code": code, "message": name, "traceback": traceback } });
    (status, [(header::CONTENT_TYPE, "application/json; charset=UTF-8")], body.to_string()).into_response()
}

async fn server_info(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let access = state.backend.access();
    let host = host(&headers);
    if access.forbids(host) {
        return refused(StatusCode::FORBIDDEN, "Host is forbidden");
    }
    if !access.trusts(host) {
        let reason = if access.trusted_client() { "Unauthorized Host domain" } else { "Unauthorized" };
        return refused(StatusCode::UNAUTHORIZED, reason);
    }
    let body = json!({ "result": session::server_info(&state.backend) });
    ([(header::CONTENT_TYPE, "application/json; charset=UTF-8")], body.to_string()).into_response()
}

/// Thumbnails and G-code files. A fake that wants a login serves them only for a one-time token (`?token=`) or the
/// API key (`X-Api-Key`).
async fn download(
    State(state): State<AppState>,
    Path(path): Path<String>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    let api_key = headers.get("X-Api-Key").and_then(|value| value.to_str().ok());
    if !state.backend.access().allows_download(host(&headers), query.get("token").map(String::as_str), api_key) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let path = state.backend.names().path_to_short(&path);
    let catalog = state.backend.catalog();
    if let Some(image) = catalog.thumbnail(&path) {
        let response = ([(header::CONTENT_TYPE, image.content_type())], image.into_bytes()).into_response();
        return match state.desk.enter_thumbnail() {
            Some(bytes) => break_off(response, bytes),
            None => response,
        };
    }
    let text = catalog.find(&path).map(GcodeFile::text);
    drop(catalog);
    let range = headers.get(header::RANGE).and_then(|value| value.to_str().ok());
    let download = Download { path, range: range.map(str::to_owned), token: query.get("token").cloned() };
    let cut = state.desk.enter(download);
    let response = match text {
        Some(text) => file_response(text.as_bytes(), range.filter(|_| !state.ignore_ranges)),
        None => StatusCode::NOT_FOUND.into_response(),
    };
    match cut {
        Some(bytes) => break_off(response, bytes),
        None => response,
    }
}

/// The connection ends after `bytes` of the body, although its head announced all of it.
fn break_off(response: Response, bytes: usize) -> Response {
    let (mut head, body) = response.into_parts();
    if let Some(length) = body.size_hint().exact() {
        head.headers.insert(header::CONTENT_LENGTH, length.into());
    }
    let body = body.into_data_stream();
    let start = body.map(move |chunk| chunk.map(|chunk| chunk.slice(..bytes.min(chunk.len())))).take(1);
    let end = stream::once(async {
        // So that the start reaches the client.
        tokio::time::sleep(CUT_AFTER).await;
        Err::<Bytes, _>(axum::Error::new(io::Error::from(io::ErrorKind::ConnectionAborted)))
    });
    Response::from_parts(head, Body::from_stream(start.chain(end)))
}

/// What a `Range` header asks of a file.
#[derive(Debug, PartialEq, Eq)]
enum Requested {
    Whole,
    Part(Range<usize>),
    Unsatisfiable,
}

/// Moonraker `components/application.py` `FileRequestHandler.get` (its copy of Tornado's `StaticFileHandler.get`)
/// with Tornado `httputil.py` `_parse_request_range` (both `master`, read on 2026-12-27): one range only, anything
/// else is ignored; a range that is the whole file is answered with 200.
fn requested(header: &str, size: usize) -> Requested {
    let Some((start, end)) = parse_range(header) else { return Requested::Whole };
    let size = i64::try_from(size).unwrap_or(i64::MAX);
    let start = start.map(|start| if start < 0 { start.saturating_add(size).max(0) } else { start });
    if start.is_some_and(|start| start >= size || end.is_some_and(|end| start >= end)) || end == Some(0) {
        return Requested::Unsatisfiable;
    }
    let (start, end) = (start.unwrap_or(0), end.map_or(size, |end| end.min(size)));
    if end - start == size {
        return Requested::Whole;
    }
    // Both lie within the file, which is in memory.
    Requested::Part(start as usize..end as usize)
}

/// Start and end (behind the last byte) as `_parse_request_range` gives them; a negative start counts from the end.
fn parse_range(header: &str) -> Option<(Option<i64>, Option<i64>)> {
    let (unit, value) = header.split_once('=')?;
    if unit.trim() != "bytes" {
        return None;
    }
    let (first, last) = value.split_once('-').unwrap_or((value, ""));
    let number = |text: &str| match text.trim() {
        "" => Some(None),
        text => text.parse::<i64>().ok().map(Some),
    };
    Some(match (number(first)?, number(last)?) {
        (None, Some(length)) if length != 0 => (Some(-length), None),
        (start, end) => (start, end.map(|end| if start.is_some() { end.saturating_add(1) } else { end })),
    })
}

fn file_response(content: &'static [u8], range: Option<&str>) -> Response {
    let size = content.len();
    let headers = [(header::CONTENT_TYPE, "application/octet-stream"), (header::ACCEPT_RANGES, "bytes")];
    match range.map_or(Requested::Whole, |range| requested(range, size)) {
        Requested::Whole => (headers, content).into_response(),
        Requested::Part(part) => {
            let content_range = format!("bytes {}-{}/{size}", part.start, part.end - 1);
            let range_header = [(header::CONTENT_RANGE, content_range)];
            (StatusCode::PARTIAL_CONTENT, headers, range_header, &content[part]).into_response()
        }
        Requested::Unsatisfiable => {
            let headers =
                [(header::CONTENT_TYPE, "text/plain".to_owned()), (header::CONTENT_RANGE, format!("bytes */{size}"))];
            (StatusCode::RANGE_NOT_SATISFIABLE, headers).into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_are_read_as_tornado_reads_them() {
        use Requested::{Part, Unsatisfiable, Whole};
        let rows = [
            ("bytes=0-9", Part(0..10)),
            ("bytes=90-", Part(90..100)),
            ("bytes=-10", Part(90..100)),
            ("bytes=-500", Whole),
            ("bytes=0-", Whole),
            ("bytes=50-500", Part(50..100)),
            ("bytes=100-", Unsatisfiable),
            ("bytes=20-10", Unsatisfiable),
            ("bytes=-0", Unsatisfiable),
            ("bytes=1-2,6-10", Whole),
            ("items=0-9", Whole),
            ("bytes=a-b", Whole),
        ];
        for (header, expected) in rows {
            assert_eq!(requested(header, 100), expected, "{header}");
        }
    }
}
