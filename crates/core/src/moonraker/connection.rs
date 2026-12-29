//! WebSocket connection to Moonraker: matches responses to their requests and forwards notifications.

use super::rpc::{self, Incoming, RpcError};
use super::silence::{LastArrival, WatchedLine};
use super::tls::Tls;
use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use thiserror::Error;
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::error::UrlError;
use tokio_tungstenite::tungstenite::http::Uri;
use tokio_tungstenite::tungstenite::{self, Message};
use tokio_tungstenite::{Connector, MaybeTlsStream, WebSocketStream};

type Socket = WebSocketStream<MaybeTlsStream<WatchedLine<TcpStream>>>;

type Replies = HashMap<u64, oneshot::Sender<Result<Value, RpcError>>>;
/// Open requests; `None` once the connection has ended.
type Pending = Arc<Mutex<Option<Replies>>>;

/// A rebooting host neither answers nor closes the socket; pings reveal that.
const KEEPALIVE: Keepalive = Keepalive {
    connect_timeout: Duration::from_secs(10),
    ping_interval: Duration::from_secs(5),
    idle_timeout: Duration::from_secs(15),
};
/// A Moonraker whose Klippy hangs keeps the socket open and pongs, but leaves requests unanswered; whoever awaits a
/// reply inline (the session, ahead of an emergency stop) must not wait for it forever. Others may wait longer:
/// [`Connection::waiting_up_to`].
const CALL_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ConnectionState {
    #[default]
    Connecting,
    Connected,
    Disconnected,
    /// Connected, but Moonraker answers only after a login ([`PrinterService::log_in`]).
    LoginRequired,
    /// The `https://` server presented a certificate nobody trusts yet; waits for
    /// [`PrinterService::trust_certificate`] or another address.
    UntrustedCertificate,
    /// Moonraker answers, but not under this address: its `allowed_hosts` does not list the host.
    AddressRefused,
}

#[derive(Debug, Clone, Copy)]
struct Keepalive {
    connect_timeout: Duration,
    ping_interval: Duration,
    /// Without a single byte (pongs included) for this long the connection counts as lost.
    idle_timeout: Duration,
}

#[derive(Debug, Error)]
pub enum CallError {
    #[error(transparent)]
    Rpc(#[from] RpcError),
    #[error("connection to Moonraker closed")]
    Closed,
    #[error("Moonraker did not answer in time")]
    TimedOut,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Notification {
    pub method: String,
    pub params: Value,
}

/// A request that has been sent; its reply is awaited with [`PendingCall::response`].
pub struct PendingCall(oneshot::Receiver<Result<Value, RpcError>>);

impl PendingCall {
    pub async fn response(self) -> Result<Value, CallError> {
        self.0.await.map_err(|_| CallError::Closed)?.map_err(CallError::from)
    }
}

/// Handle to an open connection; cheap to clone.
#[derive(Clone)]
pub struct Connection {
    outgoing: mpsc::UnboundedSender<String>,
    pending: Pending,
    next_id: Arc<AtomicU64>,
    call_timeout: Duration,
}

impl Connection {
    /// Opens the connection; notifications arrive via the returned receiver,
    /// which ends as soon as the connection closes. `tls` applies to `wss://` only.
    pub async fn open(
        url: &str,
        tls: &Tls,
    ) -> Result<(Self, mpsc::UnboundedReceiver<Notification>), tungstenite::Error> {
        Self::open_with(url, tls, KEEPALIVE).await
    }

    async fn open_with(
        url: &str,
        tls: &Tls,
        keepalive: Keepalive,
    ) -> Result<(Self, mpsc::UnboundedReceiver<Notification>), tungstenite::Error> {
        let (socket, last_arrival) = tokio::time::timeout(keepalive.connect_timeout, connect(url, tls))
            .await
            .map_err(|_| tungstenite::Error::Io(std::io::ErrorKind::TimedOut.into()))??;
        let (mut sink, mut stream) = socket.split();
        let (outgoing, mut outgoing_rx) = mpsc::unbounded_channel::<String>();
        let (notifications, notifications_rx) = mpsc::unbounded_channel();
        let pending: Pending = Arc::new(Mutex::new(Some(Replies::new())));

        tokio::spawn(async move {
            let mut ping = tokio::time::interval(keepalive.ping_interval);
            loop {
                let message = tokio::select! {
                    text = outgoing_rx.recv() => match text {
                        Some(text) => Message::text(text),
                        None => break,
                    },
                    _ = ping.tick() => Message::Ping(Vec::new().into()),
                };
                if sink.send(message).await.is_err() {
                    break;
                }
            }
            let _ = sink.close().await;
        });

        let reader_pending = Arc::clone(&pending);
        tokio::spawn(async move {
            let silence = last_arrival.silent_for(keepalive.idle_timeout);
            tokio::pin!(silence);
            loop {
                let message = tokio::select! {
                    message = stream.next() => message,
                    () = &mut silence => break,
                };
                let Some(Ok(message)) = message else { break };
                match message {
                    Message::Text(text) => dispatch(text.as_str(), &reader_pending, &notifications),
                    Message::Close(_) => break,
                    _ => {}
                }
            }
            lock(&reader_pending).take();
        });

        let connection = Self { outgoing, pending, next_id: Arc::new(AtomicU64::new(1)), call_timeout: CALL_TIMEOUT };
        Ok((connection, notifications_rx))
    }

    /// The same connection for calls that nobody awaits inline: their replies may take up to `limit`.
    pub fn waiting_up_to(&self, limit: Duration) -> Self {
        Self { call_timeout: limit, ..self.clone() }
    }

    /// A request whose reply is awaited at most [`CALL_TIMEOUT`], unless this handle waits longer; requests that may
    /// run longer (G-code, updates) are started with [`Self::start_call`] instead.
    pub async fn call(&self, method: &str, params: Option<Value>) -> Result<Value, CallError> {
        let pending = self.start_call(method, params)?;
        tokio::time::timeout(self.call_timeout, pending.response()).await.unwrap_or(Err(CallError::TimedOut))
    }

    /// Puts the request on the wire right away; only the reply is awaited. Requests started one after another
    /// therefore reach Moonraker in that order, which matters for absolute values (heater targets) and for moves.
    pub fn start_call(&self, method: &str, params: Option<Value>) -> Result<PendingCall, CallError> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (reply, response) = oneshot::channel();
        lock(&self.pending).as_mut().ok_or(CallError::Closed)?.insert(id, reply);
        if self.outgoing.send(rpc::encode_request(id, method, params)).is_err() {
            if let Some(replies) = lock(&self.pending).as_mut() {
                replies.remove(&id);
            }
            return Err(CallError::Closed);
        }
        Ok(PendingCall(response))
    }

    pub fn is_closed(&self) -> bool {
        self.outgoing.is_closed() || lock(&self.pending).is_none()
    }
}

/// Like `tokio_tungstenite::connect_async_tls_with_config`, but over a line that tells when bytes arrive.
async fn connect(url: &str, tls: &Tls) -> Result<(Socket, LastArrival), tungstenite::Error> {
    let request = url.into_client_request()?;
    let line = WatchedLine::new(TcpStream::connect(socket_address(request.uri())?).await?);
    let last_arrival = line.last_arrival();
    let connector = Connector::Rustls(tls.client_config());
    let (socket, _) = tokio_tungstenite::client_async_tls_with_config(request, line, None, Some(connector)).await?;
    Ok((socket, last_arrival))
}

/// `host:port`, with the default port of the scheme when the URL has none.
fn socket_address(url: &Uri) -> Result<String, UrlError> {
    let host = url.host().ok_or(UrlError::NoHostName)?;
    let default_port = if url.scheme_str() == Some("wss") { 443 } else { 80 };
    Ok(format!("{host}:{}", url.port_u16().unwrap_or(default_port)))
}

fn dispatch(text: &str, pending: &Pending, notifications: &mpsc::UnboundedSender<Notification>) {
    match rpc::decode(text) {
        Some(Incoming::Response { id, result }) => {
            if let Some(reply) = lock(pending).as_mut().and_then(|replies| replies.remove(&id)) {
                let _ = reply.send(result);
            }
        }
        Some(Incoming::Notification { method, params }) => {
            let _ = notifications.send(Notification { method, params });
        }
        None => log::debug!("ignoring unreadable message from Moonraker"),
    }
}

fn lock(pending: &Pending) -> std::sync::MutexGuard<'_, Option<Replies>> {
    pending.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::assert_matches;
    use tokio::io::AsyncWriteExt;
    use tokio::net::TcpListener;

    const SHORT: Keepalive = Keepalive {
        connect_timeout: Duration::from_secs(2),
        ping_interval: Duration::from_millis(50),
        idle_timeout: Duration::from_millis(300),
    };

    #[test]
    fn the_address_has_a_port_also_when_the_url_has_none() {
        let address = |url: &str| socket_address(&url.parse().unwrap()).unwrap();

        assert_eq!(address("ws://printer.local:7125/websocket"), "printer.local:7125");
        assert_eq!(address("ws://printer.local/websocket"), "printer.local:80");
        assert_eq!(address("wss://printer.local/websocket"), "printer.local:443");
        assert_eq!(address("ws://[::1]:7125/websocket"), "[::1]:7125");
    }

    #[tokio::test]
    async fn detects_a_server_that_stops_answering() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}/websocket", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            // Accept the handshake, then never read again: no pongs, no close, like a host that vanished.
            let socket = tokio_tungstenite::accept_async(stream).await.unwrap();
            tokio::time::sleep(Duration::from_secs(5)).await;
            drop(socket);
        });

        let (connection, mut notifications) = Connection::open_with(&url, &Tls::new(None), SHORT).await.unwrap();
        let ended = tokio::time::timeout(Duration::from_secs(2), notifications.recv()).await;

        assert_eq!(ended.expect("connection loss not detected"), None);
        assert_matches!(connection.call("server.info", None).await, Err(CallError::Closed));
        server.abort();
    }

    #[tokio::test]
    async fn a_long_message_over_a_slow_line_is_no_silence() {
        const PIECES: usize = 10;
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}/websocket", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut line = tokio_tungstenite::accept_async(stream).await.unwrap().into_inner();
            let text = json!({ "method": "notify_test", "params": "x".repeat(1000) }).to_string();
            // One unmasked text frame with a length of two bytes (RFC 6455, 5.2); no pong fits in between.
            let mut frame = vec![0x81, 126];
            frame.extend(u16::try_from(text.len()).unwrap().to_be_bytes());
            frame.extend(text.as_bytes());
            for piece in frame.chunks(frame.len().div_ceil(PIECES)) {
                line.write_all(piece).await.unwrap();
                tokio::time::sleep(SHORT.idle_timeout / 5).await;
            }
            tokio::time::sleep(Duration::from_secs(5)).await;
        });

        let (_connection, mut notifications) = Connection::open_with(&url, &Tls::new(None), SHORT).await.unwrap();

        assert_eq!(notifications.recv().await.map(|notification| notification.method).as_deref(), Some("notify_test"));
        // Afterwards silence counts again.
        let ended = tokio::time::timeout(Duration::from_secs(2), notifications.recv()).await;
        assert_eq!(ended.expect("connection loss not detected"), None);
        server.abort();
    }

    #[tokio::test]
    async fn gives_up_on_a_request_that_stays_unanswered() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}/websocket", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            // Reads (and so pongs) but never answers, like Moonraker waiting on a hung Klippy.
            let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
            while socket.next().await.is_some() {}
        });

        let (connection, _notifications) = Connection::open_with(&url, &Tls::new(None), SHORT).await.unwrap();
        let answer = connection.waiting_up_to(Duration::from_millis(200)).call("printer.objects.list", None).await;

        assert_matches!(answer, Err(CallError::TimedOut));
        assert!(!connection.is_closed());
        server.abort();
    }

    #[tokio::test]
    async fn pongs_keep_a_quiet_connection_open() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}/websocket", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
            // Reading answers pings; the server itself never sends anything.
            while socket.next().await.is_some() {}
        });

        let (_connection, mut notifications) = Connection::open_with(&url, &Tls::new(None), SHORT).await.unwrap();
        tokio::time::sleep(SHORT.idle_timeout * 3).await;

        assert_eq!(notifications.try_recv(), Err(mpsc::error::TryRecvError::Empty));
        server.abort();
    }
}
