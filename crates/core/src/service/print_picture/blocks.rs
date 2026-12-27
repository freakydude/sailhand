//! One block of a file over HTTP.

use crate::domain::print_picture::BlockWanted;
use crate::service::downloads::Downloads;
use crate::sources::moonraker_server::files;
use reqwest::header::{CONTENT_RANGE, HeaderMap, RANGE};
use reqwest::{Response, StatusCode};
use std::time::Duration;
use thiserror::Error;

/// A server that sends nothing for so long does not count as slow any more.
const SILENCE_LIMIT: Duration = Duration::from_secs(20);

#[derive(Debug, Error)]
pub(super) enum LoadError {
    #[error("the file is gone")]
    Gone,
    #[error("{0}")]
    Failed(String),
}

impl LoadError {
    fn failed(reason: impl ToString) -> Self {
        Self::Failed(reason.to_string())
    }
}

impl From<reqwest::Error> for LoadError {
    /// Without the URL: it holds the one-time token and the name of the file.
    fn from(error: reqwest::Error) -> Self {
        Self::failed(error.without_url())
    }
}

/// Empty past the end of the file.
pub(super) struct Block {
    pub data: Vec<u8>,
    /// Where the next block comes from, if the server sends the whole file at once.
    pub rest: Option<WholeFile>,
}

/// Loads `wanted`, from `rest` of the last block if it goes on there.
pub(super) async fn load(
    downloads: &Downloads,
    wanted: &BlockWanted,
    rest: Option<WholeFile>,
) -> Result<Block, LoadError> {
    let length = wanted.length as usize;
    if let Some(mut file) = rest.filter(|rest| rest.goes_on_at(wanted)) {
        let data = file.body.read(length).await?;
        return Ok(Block { data, rest: file.unless_at_end() });
    }
    let response = within_limit(request(downloads, wanted).await?.send()).await?;
    match response.status() {
        StatusCode::PARTIAL_CONTENT if starts_at(response.headers(), wanted.offset) => {
            Ok(Block { data: Body::new(response).read(length).await?, rest: None })
        }
        StatusCode::PARTIAL_CONTENT => Err(LoadError::failed("the server sent another part of the file")),
        // The range was ignored, or it covers the whole file: Moonraker's `FileRequestHandler.get` (`application.py`)
        // answers that with 200 like Tornado's `StaticFileHandler`.
        StatusCode::OK => {
            let mut file = WholeFile { of: wanted.clone(), body: Body::new(response) };
            file.body.skip(wanted.offset).await?;
            let data = file.body.read(length).await?;
            Ok(Block { data, rest: file.unless_at_end() })
        }
        StatusCode::RANGE_NOT_SATISFIABLE => Ok(Block { data: Vec::new(), rest: None }),
        StatusCode::NOT_FOUND => Err(LoadError::Gone),
        status => Err(LoadError::failed(format!("the server answered {status}"))),
    }
}

async fn request(downloads: &Downloads, wanted: &BlockWanted) -> Result<reqwest::RequestBuilder, LoadError> {
    let last = wanted.offset + u64::from(wanted.length).max(1) - 1;
    let request = downloads.request(&files::download_path(&wanted.filename)).await.map_err(LoadError::failed)?;
    Ok(request.header(RANGE, format!("bytes={}-{last}", wanted.offset)))
}

fn starts_at(headers: &HeaderMap, offset: u64) -> bool {
    let range = headers.get(CONTENT_RANGE).and_then(|value| value.to_str().ok());
    let start = range.and_then(|range| range.strip_prefix("bytes ")?.split('-').next()?.parse().ok());
    start == Some(offset)
}

async fn within_limit<T>(answer: impl Future<Output = reqwest::Result<T>>) -> Result<T, LoadError> {
    match tokio::time::timeout(SILENCE_LIMIT, answer).await {
        Ok(answer) => Ok(answer?),
        Err(_) => Err(LoadError::failed("the server sent nothing for too long")),
    }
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
    async fn read(&mut self, length: usize) -> Result<Vec<u8>, LoadError> {
        let mut data = Vec::with_capacity(length);
        while data.len() < length && self.fill().await? {
            self.take(length - data.len(), |bytes| data.extend_from_slice(bytes));
        }
        Ok(data)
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
            match within_limit(self.response.chunk()).await? {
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
    use std::assert_matches;

    #[tokio::test(start_paused = true)]
    async fn a_silent_server_is_given_up_after_twenty_seconds() {
        let since = tokio::time::Instant::now();

        let answer = within_limit(std::future::pending::<reqwest::Result<()>>()).await;

        assert_matches!(answer, Err(LoadError::Failed(_)));
        assert_eq!(since.elapsed().as_secs(), 20);
    }

    #[test]
    fn a_part_counts_only_if_it_starts_where_it_was_asked_for() {
        let headers = |value: &'static str| HeaderMap::from_iter([(CONTENT_RANGE, HeaderValue::from_static(value))]);

        assert!(starts_at(&headers("bytes 1048576-2097151/9000000"), 1 << 20));
        assert!(!starts_at(&headers("bytes 0-1048575/9000000"), 1 << 20));
        assert!(!starts_at(&headers("bytes */9000000"), 0));
        assert!(!starts_at(&HeaderMap::new(), 0));
    }
}
