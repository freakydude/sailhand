//! The print picture in the service: between the session, which knows the printer, and the thread that draws.
//!
//! ```text
//! session -> PictureFeed -> worker thread (reads, draws) <-> supply task (metadata, blocks) -> watch channel -> UI
//!                                archive (disk) <-^
//! ```

mod archive;
mod blocks;
mod quiet;
mod showcase;
mod supply;
mod worker;

pub use archive::PictureArchive;
pub(super) use archive::{PrinterArchive, clear};
pub(super) use supply::{FileAccess, facts_of};

use super::Event;
use crate::domain::print_picture::{PictureOrder, PrintMoment, PrintPicture};
use showcase::Showcase;
use supply::{News, Supply};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use worker::Message;

/// Lives longer than a session, so that a picture goes on after a reconnect; another printer gets a new start.
pub(super) struct PictureFeed {
    pictures: watch::Sender<Option<PrintPicture>>,
    events: mpsc::UnboundedSender<Event>,
    /// Of the printer the feed is about; `None`: nothing is kept.
    archive: Option<PrinterArchive>,
    /// `None`: no pictures wanted.
    order: Option<PictureOrder>,
    moment: Option<PrintMoment>,
    access: Option<FileAccess>,
    /// There while there is an order.
    studio: Option<Studio>,
}

impl PictureFeed {
    pub(super) fn new(
        pictures: watch::Sender<Option<PrintPicture>>,
        events: mpsc::UnboundedSender<Event>,
        archive: Option<PrinterArchive>,
    ) -> Self {
        Self { pictures, events, archive, order: None, moment: None, access: None, studio: None }
    }

    pub(super) fn archive(&self) -> Option<&PrinterArchive> {
        self.archive.as_ref()
    }

    pub(super) fn order(&mut self, order: Option<PictureOrder>) {
        self.order = order;
        match (&self.order, &self.studio) {
            (None, _) => self.studio = None,
            (Some(order), Some(studio)) => studio.tell(Message::Order(order.clone())),
            (Some(_), None) => self.open_studio(),
        }
    }

    /// Call with every status; only a change goes on.
    pub(super) fn follow(&mut self, moment: PrintMoment) {
        if self.moment.as_ref().is_some_and(|known| !tells_something_new(known, &moment)) {
            return;
        }
        if let Some(studio) = &self.studio {
            studio.tell(Message::Moment(moment.clone()));
        }
        self.moment = Some(moment);
    }

    /// Klipper is ready and its configuration known.
    pub(super) fn connect(&mut self, access: FileAccess) {
        self.set_access(Some(access));
    }

    pub(super) fn disconnect(&mut self) {
        self.set_access(None);
    }

    pub(super) fn files_changed(&self) {
        if let Some(studio) = &self.studio {
            studio.report(News::FilesChanged);
        }
    }

    /// Another printer: of the order only the size still counts, file and colours are those of the last printer.
    pub(super) fn start_over(&mut self, archive: Option<PrinterArchive>) {
        self.archive = archive;
        self.studio = None;
        self.moment = None;
        self.access = None;
        if let Some(order) = &mut self.order {
            *order = PictureOrder {
                place: order.place,
                prepared: None,
                tool_colours: Vec::new(),
                bed: None,
                ahead: Vec::new(),
                is_ahead_resting: false,
            };
            self.open_studio();
        }
    }

    fn set_access(&mut self, access: Option<FileAccess>) {
        if let Some(studio) = &self.studio {
            studio.report(News::Access(access.clone()));
        }
        self.access = access;
    }

    fn open_studio(&mut self) {
        let studio = match Studio::open(self.pictures.clone(), self.events.clone(), self.archive.clone()) {
            Ok(studio) => studio,
            Err(error) => {
                log::warn!("no print picture, the thread for it cannot start: {error}");
                return;
            }
        };
        if let Some(moment) = &self.moment {
            studio.tell(Message::Moment(moment.clone()));
        }
        if let Some(order) = &self.order {
            studio.tell(Message::Order(order.clone()));
        }
        studio.report(News::Access(self.access.clone()));
        self.studio = Some(studio);
    }
}

/// Without a job the head may move as it likes.
fn tells_something_new(known: &PrintMoment, moment: &PrintMoment) -> bool {
    if known.state.is_active() || moment.state.is_active() {
        return known != moment;
    }
    *known != PrintMoment { nozzle: known.nozzle, ..moment.clone() }
}

/// The worker thread with its supply; dropping it ends both and takes the picture away.
struct Studio {
    worker: std::sync::mpsc::Sender<Message>,
    supply: mpsc::UnboundedSender<News>,
    supplying: JoinHandle<()>,
    showcase: Showcase,
}

impl Studio {
    /// Must be called within the async runtime.
    fn open(
        pictures: watch::Sender<Option<PrintPicture>>,
        events: mpsc::UnboundedSender<Event>,
        archive: Option<PrinterArchive>,
    ) -> std::io::Result<Self> {
        let (worker, messages) = std::sync::mpsc::channel();
        let (supply, news) = mpsc::unbounded_channel();
        worker::start(messages, supply.clone(), archive)?;
        let showcase = Showcase::new(pictures);
        let supplying = tokio::spawn(Supply::new(worker.clone(), showcase.clone(), events).run(news));
        Ok(Self { worker, supply, supplying, showcase })
    }

    fn tell(&self, message: Message) {
        let _ = self.worker.send(message);
    }

    fn report(&self, news: News) {
        let _ = self.supply.send(news);
    }
}

impl Drop for Studio {
    /// With the aborted task the last sender to the thread goes, which ends it.
    fn drop(&mut self) {
        self.supplying.abort();
        self.showcase.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::print_picture::{Covered, PicturePlace, PixelSize};
    use crate::sources::klipper::PrintState;

    fn order() -> PictureOrder {
        PictureOrder {
            place: PicturePlace { size: PixelSize { width: 100, height: 100 }, covered: Covered::default() },
            prepared: Some("a.gcode".into()),
            tool_colours: Vec::new(),
            bed: None,
            ahead: Vec::new(),
            is_ahead_resting: false,
        }
    }

    fn moment(state: PrintState, nozzle: [f32; 2]) -> PrintMoment {
        PrintMoment { state, filename: "a.gcode".into(), file_position: 0, nozzle, excluded: Vec::new() }
    }

    #[tokio::test]
    async fn there_is_a_thread_only_while_a_picture_is_wanted() {
        let mut feed = PictureFeed::new(watch::Sender::new(None), mpsc::unbounded_channel().0, None);
        feed.follow(moment(PrintState::Printing, [0.0, 0.0]));
        assert!(feed.studio.is_none());

        feed.order(Some(order()));
        let news = feed.studio.as_ref().unwrap().supply.clone();
        assert!(!news.is_closed());

        feed.order(None);
        assert!(feed.studio.is_none());
        // The supply task ends, and with it the thread.
        news.closed().await;
    }

    #[test]
    fn where_the_head_is_counts_only_during_a_job() {
        let (here, there) = ([0.0, 0.0], [9.0, 9.0]);
        let [idle, printing] = [PrintState::Standby, PrintState::Printing];

        assert!(!tells_something_new(&moment(idle, here), &moment(idle, there)));
        assert!(!tells_something_new(&moment(printing, here), &moment(printing, here)));
        assert!(tells_something_new(&moment(printing, here), &moment(printing, there)));
        assert!(tells_something_new(&moment(idle, here), &moment(printing, here)));
    }
}
