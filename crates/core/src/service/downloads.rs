//! Files from Moonraker over HTTP; an authorized display shows a one-time token from its connection with each request.
//! A download may take as long as it needs, only silence ends it: over a thin line a slow one still arrives.

use crate::moonraker::access;
use crate::moonraker::{Connection, Endpoint};
use reqwest::StatusCode;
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
    pub(super) fn failed(reason: impl ToString) -> Self {
        Self::Failed(reason.to_string())
    }

    /// Of an answer without the file.
    pub(super) fn of_status(status: StatusCode) -> Self {
        match status {
            StatusCode::NOT_FOUND => Self::Gone,
            status => Self::failed(format!("the server answered {status}")),
        }
    }
}

impl From<reqwest::Error> for LoadError {
    /// Without the URL: it holds the one-time token and the name of the file.
    fn from(error: reqwest::Error) -> Self {
        Self::failed(error.without_url())
    }
}

/// Waits for the head or the next piece of an answer.
pub(super) async fn unless_silent<T>(answer: impl Future<Output = reqwest::Result<T>>) -> Result<T, LoadError> {
    match tokio::time::timeout(SILENCE_LIMIT, answer).await {
        Ok(answer) => Ok(answer?),
        Err(_) => Err(LoadError::failed("the server sent nothing for too long")),
    }
}

/// The way to the files of one Moonraker, as long as the session lasts.
#[derive(Clone)]
pub(super) struct Downloads {
    pub(super) connection: Connection,
    pub(super) http: reqwest::Client,
    pub(super) endpoint: Endpoint,
    pub(super) is_authorized: bool,
}

impl Downloads {
    /// A request for `path`, relative to the server and not encoded. The token counts for one request and a few
    /// seconds only, so send it at once.
    pub(super) async fn request(&self, path: &str) -> Result<reqwest::RequestBuilder, LoadError> {
        let token = if self.is_authorized {
            Some(access::oneshot_token(&self.connection).await.map_err(LoadError::failed)?)
        } else {
            None
        };
        let url = self.endpoint.download_url(path, token.as_deref()).map_err(LoadError::failed)?;
        Ok(self.http.get(url))
    }

    /// The whole file.
    pub(super) async fn get(&self, path: &str) -> Result<Vec<u8>, LoadError> {
        let mut response = unless_silent(self.request(path).await?.send()).await?;
        if !response.status().is_success() {
            return Err(LoadError::of_status(response.status()));
        }
        let mut data = Vec::new();
        while let Some(piece) = unless_silent(response.chunk()).await? {
            data.extend_from_slice(&piece);
        }
        Ok(data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::assert_matches;

    #[tokio::test(start_paused = true)]
    async fn a_silent_server_is_given_up_after_twenty_seconds() {
        let since = tokio::time::Instant::now();

        let answer = unless_silent(std::future::pending::<reqwest::Result<()>>()).await;

        assert_matches!(answer, Err(LoadError::Failed(_)));
        assert_eq!(since.elapsed().as_secs(), 20);
    }
}
