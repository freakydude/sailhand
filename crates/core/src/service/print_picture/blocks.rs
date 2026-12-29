//! One block of a file over HTTP.

use crate::domain::print_picture::BlockWanted;
use crate::service::downloads::{Downloads, LoadError, unless_silent};
use crate::sources::moonraker_server::files;
use reqwest::header::{CONTENT_RANGE, HeaderMap, RANGE};
use reqwest::{Response, StatusCode};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// What has arrived of a block. It outlives a request that breaks off, so that the next one goes on there.
#[derive(Clone, Default)]
pub(super) struct Received(Arc<Mutex<Vec<u8>>>);

impl Received {
    pub fn count(&self) -> usize {
        self.lock().len()
    }

    fn append(&self, bytes: &[u8]) {
        self.lock().extend_from_slice(bytes);
    }

    fn take(&self) -> Vec<u8> {
        std::mem::take(&mut self.lock())
    }

    /// The part of `wanted` still to come.
    fn missing_of(&self, wanted: &BlockWanted) -> BlockWanted {
        let count = u32::try_from(self.count()).unwrap_or(u32::MAX).min(wanted.length);
        BlockWanted { offset: wanted.offset + u64::from(count), length: wanted.length - count, ..wanted.clone() }
    }

    fn lock(&self) -> MutexGuard<'_, Vec<u8>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Empty past the end of the file.
pub(super) struct Block {
    pub data: Vec<u8>,
    /// Where the next block comes from, if the server sends the whole file at once.
    pub rest: Option<WholeFile>,
}

/// Loads what `received` lacks of `wanted`, from `rest` of the last block if it goes on there.
pub(super) async fn load(
    downloads: &Downloads,
    wanted: &BlockWanted,
    rest: Option<WholeFile>,
    received: &Received,
) -> Result<Block, LoadError> {
    let missing = received.missing_of(wanted);
    let rest = if missing.length == 0 { None } else { load_missing(downloads, &missing, rest, received).await? };
    Ok(Block { data: received.take(), rest })
}

async fn load_missing(
    downloads: &Downloads,
    missing: &BlockWanted,
    rest: Option<WholeFile>,
    received: &Received,
) -> Result<Option<WholeFile>, LoadError> {
    let length = missing.length as usize;
    if let Some(mut file) = rest.filter(|rest| rest.goes_on_at(missing)) {
        file.body.read(length, received).await?;
        return Ok(file.unless_at_end());
    }
    let response = unless_silent(request(downloads, missing).await?.send()).await?;
    match response.status() {
        StatusCode::PARTIAL_CONTENT if starts_at(response.headers(), missing.offset) => {
            Body::new(response).read(length, received).await?;
            Ok(None)
        }
        StatusCode::PARTIAL_CONTENT => Err(LoadError::failed("the server sent another part of the file")),
        // The range was ignored, or it covers the whole file: Moonraker's `FileRequestHandler.get` (`application.py`)
        // answers that with 200 like Tornado's `StaticFileHandler`.
        StatusCode::OK => {
            let mut file = WholeFile { of: missing.clone(), body: Body::new(response) };
            file.body.skip(missing.offset).await?;
            file.body.read(length, received).await?;
            Ok(file.unless_at_end())
        }
        StatusCode::RANGE_NOT_SATISFIABLE => Ok(None),
        status => Err(LoadError::of_status(status)),
    }
}

async fn request(downloads: &Downloads, wanted: &BlockWanted) -> Result<reqwest::RequestBuilder, LoadError> {
    let last = wanted.offset + u64::from(wanted.length).max(1) - 1;
    let request = downloads.request(&files::download_path(&wanted.filename)).await?;
    Ok(request.header(RANGE, format!("bytes={}-{last}", wanted.offset)))
}

fn starts_at(headers: &HeaderMap, offset: u64) -> bool {
    let range = headers.get(CONTENT_RANGE).and_then(|value| value.to_str().ok());
    let start = range.and_then(|range| range.strip_prefix("bytes ")?.split('-').next()?.parse().ok());
    start == Some(offset)
}

/// A file on its way from its first byte on, read block by block.
pub(super) struct WholeFile {
    of: BlockWanted,
    body: Body,
}

impl WholeFile {
    fn goes_on_at(&self, wanted: &BlockWanted) -> bool {
        self.of.filename == wanted.filename
            && self.of.modified == wanted.modified
            && self.body.position == wanted.offset
    }

    fn unless_at_end(self) -> Option<Self> {
        (!self.body.is_at_end()).then_some(self)
    }
}

/// The body of an answer; what arrives beyond a block waits for the next one.
struct Body {
    response: Response,
    /// Of the next byte read, from the start of the body.
    position: u64,
    length: Option<u64>,
    pending: Vec<u8>,
    has_ended: bool,
}

impl Body {
    fn new(response: Response) -> Self {
        Self { length: response.content_length(), response, position: 0, pending: Vec::new(), has_ended: false }
    }

    fn is_at_end(&self) -> bool {
        self.pending.is_empty() && (self.has_ended || self.length == Some(self.position))
    }

    /// Less than `length` only at the end.
    async fn read(&mut self, length: usize, received: &Received) -> Result<(), LoadError> {
        let end = self.position + length as u64;
        while self.position < end && self.fill().await? {
            let left = usize::try_from(end - self.position).unwrap_or(usize::MAX);
            self.take(left, |bytes| received.append(bytes));
        }
        Ok(())
    }

    async fn skip(&mut self, bytes: u64) -> Result<(), LoadError> {
        while self.position < bytes && self.fill().await? {
            let left = usize::try_from(bytes - self.position).unwrap_or(usize::MAX);
            self.take(left, |_| {});
        }
        Ok(())
    }

    fn take(&mut self, most: usize, use_bytes: impl FnOnce(&[u8])) {
        let count = most.min(self.pending.len());
        use_bytes(&self.pending[..count]);
        self.pending.drain(..count);
        self.position += count as u64;
    }

    /// Waits for bytes if none are there; false at the end.
    async fn fill(&mut self) -> Result<bool, LoadError> {
        while self.pending.is_empty() && !self.is_at_end() {
            match unless_silent(self.response.chunk()).await? {
                Some(chunk) => self.pending.extend_from_slice(&chunk),
                None => self.has_ended = true,
            }
        }
        Ok(!self.pending.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::header::HeaderValue;

    #[test]
    fn a_part_counts_only_if_it_starts_where_it_was_asked_for() {
        let headers = |value: &'static str| HeaderMap::from_iter([(CONTENT_RANGE, HeaderValue::from_static(value))]);

        assert!(starts_at(&headers("bytes 1048576-2097151/9000000"), 1 << 20));
        assert!(!starts_at(&headers("bytes 0-1048575/9000000"), 1 << 20));
        assert!(!starts_at(&headers("bytes */9000000"), 0));
        assert!(!starts_at(&HeaderMap::new(), 0));
    }
}
