//! Downloads the package of an update into a folder of the app, with progress; Android's own installer takes it from
//! there and checks that it is signed with the key of the installed app.

use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::sync::watch;

/// A connection that delivers nothing for this long ends the download as failed.
const STALL_TIMEOUT: Duration = Duration::from_secs(30);
const PACKAGE_PREFIX: &str = "sailhand-";
const PACKAGE_SUFFIX: &str = ".apk";
/// Written until complete, then renamed: a complete file is never mistaken for a broken one.
const PARTIAL_SUFFIX: &str = ".part";

#[derive(Debug, Clone, PartialEq)]
pub enum DownloadState {
    Running {
        received_bytes: u64,
        /// From `Content-Length`; `None` if the server does not say.
        total_bytes: Option<u64>,
    },
    Done {
        file: PathBuf,
    },
    Failed {
        reason: String,
    },
}

/// Where the package of `version` is kept in `folder`.
pub fn package_file(folder: &Path, version: &str) -> PathBuf {
    folder.join(format!("{PACKAGE_PREFIX}{version}{PACKAGE_SUFFIX}"))
}

/// Removes the packages in `folder` other than `keep`, complete or not: installed or replaced by a newer release.
pub fn remove_packages_except(folder: &Path, keep: Option<&Path>) {
    let Ok(entries) = std::fs::read_dir(folder) else { return };
    for path in entries.flatten().map(|entry| entry.path()) {
        let name = path.file_name().and_then(|name| name.to_str()).unwrap_or_default();
        let ours = name.starts_with(PACKAGE_PREFIX)
            && (name.ends_with(PACKAGE_SUFFIX) || name.ends_with(&format!("{PACKAGE_SUFFIX}{PARTIAL_SUFFIX}")));
        if ours
            && Some(path.as_path()) != keep
            && let Err(error) = std::fs::remove_file(&path)
        {
            log::debug!("cannot remove {}: {error}", path.display());
        }
    }
}

/// A download running in the background; dropping it does not stop it, [`Download::cancel`] does.
pub struct Download {
    states: watch::Receiver<DownloadState>,
    cancel: watch::Sender<bool>,
}

impl Download {
    /// Downloads `url` to `file`; a complete `file` from before is used as it is.
    pub fn start(runtime: &tokio::runtime::Handle, url: String, file: PathBuf) -> Self {
        let (state, states) = watch::channel(DownloadState::Running { received_bytes: 0, total_bytes: None });
        let (cancel, mut cancelled) = watch::channel(false);
        runtime.spawn(async move {
            let result = if file.exists() {
                Some(Ok(()))
            } else {
                tokio::select! {
                    result = download(&url, &file, &state) => Some(result),
                    _ = cancelled.wait_for(|cancelled| *cancelled) => None,
                }
            };
            // Ends without a last state: whoever cancelled knows. The partial file is closed by now, so it can go
            // (Windows refuses to remove an open file).
            let Some(result) = result else {
                let _ = tokio::fs::remove_file(partial_file(&file)).await;
                return;
            };
            state.send_replace(match result {
                Ok(()) => DownloadState::Done { file },
                Err(reason) => {
                    log::info!("update download failed: {reason}");
                    DownloadState::Failed { reason }
                }
            });
        });
        Self { states, cancel }
    }

    /// Follows the download; the sender closes when it ends, also when cancelled.
    pub fn states(&self) -> watch::Receiver<DownloadState> {
        self.states.clone()
    }

    /// Stops the download and removes what arrived so far.
    pub fn cancel(&self) {
        self.cancel.send_replace(true);
    }
}

fn partial_file(file: &Path) -> PathBuf {
    let mut name = file.as_os_str().to_owned();
    name.push(PARTIAL_SUFFIX);
    PathBuf::from(name)
}

async fn download(url: &str, file: &Path, state: &watch::Sender<DownloadState>) -> Result<(), String> {
    let user_agent = format!("sailhand/{}", crate::VERSION);
    // Reading the system's roots touches the file system once.
    let client = tokio::task::spawn_blocking(move || crate::moonraker::public_http_client(&user_agent))
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| error.to_string())?;
    let mut response = client
        .get(url)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|error| error.to_string())?;
    let total_bytes = response.content_length();
    if let Some(folder) = file.parent() {
        tokio::fs::create_dir_all(folder).await.map_err(|error| error.to_string())?;
    }
    let partial = partial_file(file);
    let mut written = tokio::fs::File::create(&partial).await.map_err(|error| error.to_string())?;
    let mut received_bytes = 0;
    loop {
        let chunk = tokio::time::timeout(STALL_TIMEOUT, response.chunk())
            .await
            .map_err(|_| format!("nothing arrived for {} s", STALL_TIMEOUT.as_secs()))?
            .map_err(|error| error.to_string())?;
        let Some(chunk) = chunk else { break };
        written.write_all(&chunk).await.map_err(|error| error.to_string())?;
        received_bytes += chunk.len() as u64;
        state.send_replace(DownloadState::Running { received_bytes, total_bytes });
    }
    if total_bytes.is_some_and(|total| total != received_bytes) {
        return Err(format!("only {received_bytes} of {} bytes arrived", total_bytes.unwrap_or_default()));
    }
    written.sync_all().await.map_err(|error| error.to_string())?;
    drop(written);
    tokio::fs::rename(&partial, file).await.map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncReadExt;
    use tokio::net::TcpListener;

    /// Serves one request: a `Content-Length` of `claimed` bytes, then `body` and the end of the connection.
    async fn server(body: &'static [u8], claimed: usize) -> String {
        serve(body, claimed, false).await
    }

    /// Like [`server`], but `hold` keeps the connection open after `body`, as a stalled download.
    async fn serve(body: &'static [u8], claimed: usize, hold: bool) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = vec![0; 4096];
            let _ = socket.read(&mut request).await;
            let header = format!("HTTP/1.1 200 OK\r\nContent-Length: {claimed}\r\nConnection: close\r\n\r\n");
            socket.write_all(header.as_bytes()).await.unwrap();
            socket.write_all(body).await.unwrap();
            if hold {
                tokio::time::sleep(STALL_TIMEOUT).await;
            }
        });
        format!("http://{address}/sailhand.apk")
    }

    async fn finished(download: &Download) -> DownloadState {
        let mut states = download.states();
        states.wait_for(|state| !matches!(state, DownloadState::Running { .. })).await.unwrap().clone()
    }

    #[tokio::test]
    async fn the_package_arrives_complete_under_its_name() {
        let folder = tempfile::tempdir().unwrap();
        let file = package_file(folder.path(), "0.8.4");
        let url = server(b"package", 7).await;

        let download = Download::start(&tokio::runtime::Handle::current(), url, file.clone());

        assert_eq!(finished(&download).await, DownloadState::Done { file: file.clone() });
        assert_eq!(std::fs::read(&file).unwrap(), b"package");
        assert!(!partial_file(&file).exists());
    }

    #[tokio::test]
    async fn a_cut_off_download_leaves_no_package() {
        let folder = tempfile::tempdir().unwrap();
        let file = package_file(folder.path(), "0.8.4");
        let url = server(b"pack", 7).await;

        let download = Download::start(&tokio::runtime::Handle::current(), url, file.clone());

        assert!(matches!(finished(&download).await, DownloadState::Failed { .. }));
        assert!(!file.exists());
    }

    #[tokio::test]
    async fn a_complete_package_from_before_is_not_downloaded_again() {
        let folder = tempfile::tempdir().unwrap();
        let file = package_file(folder.path(), "0.8.4");
        std::fs::write(&file, b"package").unwrap();

        // Nothing listens on port 9 (discard): a request would fail.
        let download =
            Download::start(&tokio::runtime::Handle::current(), "http://127.0.0.1:9/".to_owned(), file.clone());

        assert_eq!(finished(&download).await, DownloadState::Done { file });
    }

    #[tokio::test]
    async fn cancelling_removes_what_arrived() {
        let folder = tempfile::tempdir().unwrap();
        let file = package_file(folder.path(), "0.8.4");
        let url = serve(b"pack", 7, true).await;
        let download = Download::start(&tokio::runtime::Handle::current(), url, file.clone());
        let mut states = download.states();
        states.wait_for(|state| matches!(state, DownloadState::Running { received_bytes: 4, .. })).await.unwrap();
        assert!(partial_file(&file).exists());

        download.cancel();

        // The task ends after removing the partial file.
        while states.changed().await.is_ok() {}
        assert!(!partial_file(&file).exists() && !file.exists());
    }

    #[test]
    fn only_the_wanted_package_stays() {
        let folder = tempfile::tempdir().unwrap();
        let keep = package_file(folder.path(), "0.8.4");
        let old = package_file(folder.path(), "0.8.0");
        for file in [&keep, &old, &partial_file(&old), &folder.path().join("settings.conf")] {
            std::fs::write(file, b"x").unwrap();
        }

        remove_packages_except(folder.path(), Some(&keep));

        assert!(keep.exists());
        assert!(!old.exists() && !partial_file(&old).exists());
        assert!(folder.path().join("settings.conf").exists());
    }
}
