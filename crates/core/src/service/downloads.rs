//! Files from Moonraker over HTTP; an authorized display shows a one-time token from its connection with each request.

use crate::moonraker::access;
use crate::moonraker::{Connection, Endpoint};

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
    pub(super) async fn request(&self, path: &str) -> Result<reqwest::RequestBuilder, String> {
        let token = if self.is_authorized {
            Some(access::oneshot_token(&self.connection).await.map_err(|error| error.to_string())?)
        } else {
            None
        };
        let url = self.endpoint.download_url(path, token.as_deref())?;
        Ok(self.http.get(url))
    }

    /// The whole file.
    pub(super) async fn get(&self, path: &str) -> Result<Vec<u8>, String> {
        let response = self.request(path).await?.send().await.map_err(|error| error.to_string())?;
        let response = response.error_for_status().map_err(|error| error.to_string())?;
        Ok(response.bytes().await.map_err(|error| error.to_string())?.to_vec())
    }
}
