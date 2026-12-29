//! The G-code downloads of a running fake as a test sees them: what was asked for, and connections that break.

use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard, PoisonError};

/// A request for a G-code file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Download {
    pub path: String,
    /// The `Range` header as it was sent.
    pub range: Option<String>,
    /// The one-time token (`?token=`).
    pub token: Option<String>,
}

#[derive(Debug, Default)]
pub(crate) struct DownloadDesk(Mutex<Desk>);

#[derive(Debug, Default)]
struct Desk {
    downloads: Vec<Download>,
    /// Bytes after which each of the next answers breaks off.
    cuts: VecDeque<usize>,
    /// The same for the thumbnails.
    thumbnail_cuts: VecDeque<usize>,
}

impl DownloadDesk {
    /// `Some` if the thumbnail asked for has to break off after so many bytes.
    pub fn enter_thumbnail(&self) -> Option<usize> {
        self.lock().thumbnail_cuts.pop_front()
    }

    pub fn cut_next_thumbnail(&self, bytes: usize) {
        self.lock().thumbnail_cuts.push_back(bytes);
    }

    /// Notes the request; `Some` if the answer has to break off after so many bytes.
    pub fn enter(&self, download: Download) -> Option<usize> {
        let mut desk = self.lock();
        desk.downloads.push(download);
        desk.cuts.pop_front()
    }

    pub fn downloads(&self) -> Vec<Download> {
        self.lock().downloads.clone()
    }

    pub fn cut_next(&self, bytes: usize) {
        self.lock().cuts.push_back(bytes);
    }

    fn lock(&self) -> MutexGuard<'_, Desk> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
