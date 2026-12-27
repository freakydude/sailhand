//! Where the newest picture stands for the UI.
//!
//! Only tasks and threads of normal priority come here: a `watch` channel locks for the moment of an exchange, and
//! whoever holds that lock at idle priority could keep the UI waiting.

use crate::domain::print_picture::PrintPicture;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::sync::watch;

/// The place in the service for the pictures of one worker; closed, it shows nothing more of it.
#[derive(Clone)]
pub(super) struct Showcase {
    pictures: watch::Sender<Option<PrintPicture>>,
    /// Read and written only inside `send_if_modified`, so nothing slips in after closing.
    is_closed: Arc<AtomicBool>,
}

impl Showcase {
    pub(super) fn new(pictures: watch::Sender<Option<PrintPicture>>) -> Self {
        Self { pictures, is_closed: Arc::default() }
    }

    pub(super) fn show(&self, picture: Option<PrintPicture>) {
        self.pictures.send_if_modified(|shown| {
            if self.is_closed.load(Ordering::Relaxed) || (shown.is_none() && picture.is_none()) {
                return false;
            }
            *shown = picture;
            true
        });
    }

    /// Takes the picture away for good.
    pub(super) fn close(&self) {
        self.pictures.send_if_modified(|shown| {
            self.is_closed.store(true, Ordering::Relaxed);
            shown.take().is_some()
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::print_picture::PictureImage;

    fn picture(filename: &str) -> Option<PrintPicture> {
        let image = PictureImage { width: 1, height: 1, pixels: vec![0; 4] };
        Some(PrintPicture { filename: filename.into(), image })
    }

    #[test]
    fn a_closed_showcase_shows_nothing_more() {
        let (pictures, mut shown) = watch::channel(None);
        let showcase = Showcase::new(pictures.clone());
        showcase.show(picture("old.gcode"));
        assert_eq!(*shown.borrow_and_update(), picture("old.gcode"));

        showcase.close();
        assert!(shown.has_changed().unwrap());
        assert_eq!(*shown.borrow_and_update(), None);
        showcase.show(picture("old.gcode"));
        assert!(!shown.has_changed().unwrap());

        Showcase::new(pictures).show(picture("new.gcode"));
        assert_eq!(*shown.borrow_and_update(), picture("new.gcode"));
    }
}
