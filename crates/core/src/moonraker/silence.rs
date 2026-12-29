//! Tells a dead line from a slow one: what counts is the last byte that arrived, not the last complete message.

use std::io;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::time::Instant;

/// When the last bytes arrived on a [`WatchedLine`].
#[derive(Clone)]
pub(super) struct LastArrival(Arc<Mutex<Instant>>);

impl LastArrival {
    /// Returns once nothing has arrived for `limit`.
    pub async fn silent_for(&self, limit: Duration) {
        loop {
            let end = *self.lock() + limit;
            if end <= Instant::now() {
                return;
            }
            tokio::time::sleep_until(end).await;
        }
    }

    fn note(&self) {
        *self.lock() = Instant::now();
    }

    fn lock(&self) -> MutexGuard<'_, Instant> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Passes everything on and notes when bytes arrive.
pub(super) struct WatchedLine<S> {
    line: S,
    last_arrival: LastArrival,
}

impl<S> WatchedLine<S> {
    pub fn new(line: S) -> Self {
        Self { line, last_arrival: LastArrival(Arc::new(Mutex::new(Instant::now()))) }
    }

    pub fn last_arrival(&self) -> LastArrival {
        self.last_arrival.clone()
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for WatchedLine<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let before = buffer.filled().len();
        let read = Pin::new(&mut self.line).poll_read(context, buffer);
        if buffer.filled().len() > before {
            self.last_arrival.note();
        }
        read
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for WatchedLine<S> {
    fn poll_write(mut self: Pin<&mut Self>, context: &mut Context<'_>, bytes: &[u8]) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.line).poll_write(context, bytes)
    }

    fn poll_flush(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.line).poll_flush(context)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.line).poll_shutdown(context)
    }
}
