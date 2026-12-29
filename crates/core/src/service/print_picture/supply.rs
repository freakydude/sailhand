//! Gets the worker what it needs from Moonraker, one request at a time, and hands its pictures on. While the worker
//! draws a block, the next one is loaded in advance.

use super::blocks::{self, Block, Received, WholeFile};
use super::showcase::Showcase;
use super::worker::Message;
use crate::color::parse_hex;
use crate::domain::print_picture::{BlockWanted, FileFacts, PictureImage, PrintPicture};
use crate::service::Event;
use crate::service::downloads::{Downloads, LoadError};
use crate::service::retry::RetryDelay;
use crate::sources::gcode_file::Dialect;
use crate::sources::moonraker_server::files::{self, FileMetadata, ThumbnailImage};
use std::pin::Pin;
use std::time::Duration;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use tokio::time::Instant;

/// The longest pause after a failed request.
const LONGEST_RETRY_DELAY: Duration = Duration::from_mins(1);

/// The way to the files while Moonraker and Klipper are there.
#[derive(Clone)]
pub(in crate::service) struct FileAccess {
    pub(in crate::service) downloads: Downloads,
    /// In mm, from Klipper's configuration.
    pub(in crate::service) filament_diameter: f32,
}

/// What the supply is told by the worker and by the session.
pub(super) enum News {
    FactsWanted(String),
    BlockWanted(BlockWanted),
    BlockUnwanted,
    Picture(Option<PrintPicture>),
    /// Of this file, for the lists.
    Portrait(String, PictureImage),
    /// `None`: the connection is gone.
    Access(Option<FileAccess>),
    /// Moonraker's list of G-code files changed, or what it knows about them.
    FilesChanged,
}

type Job = Pin<Box<dyn Future<Output = Answer> + Send>>;

enum Answer {
    Facts(Result<Option<FileFacts>, String>),
    Block(BlockWanted, Result<Block, BrokenOff>),
}

/// A block that did not arrive completely.
struct BrokenOff {
    error: LoadError,
    /// A part of it came this time.
    has_progress: bool,
}

pub(super) struct Supply {
    worker: std::sync::mpsc::Sender<Message>,
    showcase: Showcase,
    events: UnboundedSender<Event>,
    access: Option<FileAccess>,
    /// The file the picture is about, with what the worker knows of it.
    filename: Option<String>,
    facts: Option<FileFacts>,
    are_facts_due: bool,
    /// The block to load next.
    wanted: Option<BlockWanted>,
    /// The worker has nothing to do without the block wanted; otherwise it is loaded in advance.
    is_awaited: bool,
    /// Loaded in advance, until the worker asks for it.
    in_advance: Option<(BlockWanted, Vec<u8>)>,
    rest: Option<WholeFile>,
    /// Of the block asked for last.
    received: Option<(BlockWanted, Received)>,
    facts_pause: Pause,
    block_pause: Pause,
}

impl Supply {
    pub(super) fn new(
        worker: std::sync::mpsc::Sender<Message>,
        showcase: Showcase,
        events: UnboundedSender<Event>,
    ) -> Self {
        Self {
            worker,
            showcase,
            events,
            access: None,
            filename: None,
            facts: None,
            are_facts_due: false,
            wanted: None,
            is_awaited: false,
            in_advance: None,
            rest: None,
            received: None,
            facts_pause: Pause::default(),
            block_pause: Pause::default(),
        }
    }

    /// Runs until nobody sends news any more.
    pub(super) async fn run(mut self, mut news: UnboundedReceiver<News>) {
        let mut job: Option<Job> = None;
        loop {
            if job.is_none() {
                job = self.next_job();
            }
            let answer = async {
                match &mut job {
                    Some(job) => job.await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                told = news.recv() => {
                    let Some(told) = told else { return };
                    if self.take_note(told) {
                        job = None;
                    }
                }
                answer = answer => {
                    job = None;
                    self.take(answer);
                }
            }
        }
    }

    /// True if a request on its way may be about something that no longer counts.
    fn take_note(&mut self, news: News) -> bool {
        match news {
            News::Picture(picture) => {
                self.showcase.show(picture);
                return false;
            }
            News::Portrait(filename, PictureImage { width, height, pixels }) => {
                let image = ThumbnailImage::Rgba { width, height, pixels };
                let _ = self.events.send(Event::Thumbnail { filename, image, is_own: true });
                return false;
            }
            News::FactsWanted(filename) => {
                self.filename = Some(filename);
                self.facts = None;
                self.are_facts_due = true;
                self.forget_block();
            }
            News::BlockWanted(wanted) => return self.want(wanted),
            News::BlockUnwanted => self.forget_block(),
            News::Access(access) => {
                self.access = access;
                // The file may have changed meanwhile, and the filament diameter with a new configuration.
                self.are_facts_due = self.filename.is_some();
                self.rest = None;
                self.facts_pause = Pause::default();
                self.block_pause = Pause::default();
            }
            News::FilesChanged => {
                self.are_facts_due = self.filename.is_some();
                self.facts_pause = Pause::default();
            }
        }
        true
    }

    /// True if a request on its way is about something else.
    fn want(&mut self, wanted: BlockWanted) -> bool {
        if let Some((block, data)) = self.in_advance.take()
            && block == wanted
        {
            self.hand_over(block, data);
            return false;
        }
        self.is_awaited = true;
        let is_new = self.wanted.as_ref() != Some(&wanted);
        self.wanted = Some(wanted);
        is_new
    }

    /// The worker has something to do again, time to load the block after it.
    fn hand_over(&mut self, block: BlockWanted, data: Vec<u8>) {
        self.is_awaited = false;
        self.wanted = match &self.facts {
            Some(facts) if !data.is_empty() => facts.block_at(block.offset + data.len() as u64),
            _ => None,
        };
        self.tell(Message::Block(block, data));
    }

    fn next_job(&mut self) -> Option<Job> {
        let access = self.access.clone()?;
        if self.are_facts_due {
            let (filename, pause) = (self.filename.clone()?, self.facts_pause.until);
            return Some(Box::pin(async move {
                wait_until(pause).await;
                Answer::Facts(fetch_facts(&access, &filename).await)
            }));
        }
        let (wanted, rest, pause) = (self.wanted.clone()?, self.rest.take(), self.block_pause.until);
        let received = self.received_of(&wanted);
        Some(Box::pin(async move {
            wait_until(pause).await;
            let count = received.count();
            let block = blocks::load(&access.downloads, &wanted, rest, &received).await;
            let block = block.map_err(|error| BrokenOff { error, has_progress: received.count() > count });
            Answer::Block(wanted, block)
        }))
    }

    /// What is there of this block already; another one starts empty.
    fn received_of(&mut self, wanted: &BlockWanted) -> Received {
        match &self.received {
            Some((block, received)) if block == wanted => received.clone(),
            _ => self.received.insert((wanted.clone(), Received::default())).1.clone(),
        }
    }

    fn take(&mut self, answer: Answer) {
        match answer {
            Answer::Facts(Ok(facts)) => {
                self.are_facts_due = false;
                self.facts_pause = Pause::default();
                if self.facts != facts {
                    // Blocks of the file as it was are of no use any more.
                    self.forget_block();
                    self.facts.clone_from(&facts);
                }
                if let Some(filename) = self.filename.clone() {
                    self.tell(Message::Facts(filename, facts));
                }
            }
            Answer::Facts(Err(error)) => {
                let delay = self.facts_pause.lengthen();
                log::debug!("no metadata for the print picture, asking again in {} s: {error}", delay.as_secs());
            }
            Answer::Block(wanted, Ok(block)) => {
                self.block_pause = Pause::default();
                self.wanted = None;
                self.received = None;
                self.rest = block.rest;
                if self.is_awaited {
                    self.hand_over(wanted, block.data);
                } else {
                    self.in_advance = Some((wanted, block.data));
                }
            }
            Answer::Block(wanted, Err(BrokenOff { error, has_progress })) => {
                // Without metadata any more it is really gone.
                self.are_facts_due |= matches!(error, LoadError::Gone);
                let is_first = self.block_pause.until.is_none();
                if has_progress {
                    self.block_pause = Pause::default();
                }
                let delay = self.block_pause.lengthen();
                let level = if is_first { log::Level::Info } else { log::Level::Debug };
                log::log!(
                    level,
                    "cannot load the file for the print picture at {}, trying again in {} s: {error}",
                    wanted.offset,
                    delay.as_secs()
                );
            }
        }
    }

    fn forget_block(&mut self) {
        self.wanted = None;
        self.is_awaited = false;
        self.in_advance = None;
        self.rest = None;
        self.received = None;
    }

    fn tell(&self, message: Message) {
        // The worker ends only after this side.
        let _ = self.worker.send(message);
    }
}

/// How long to leave Moonraker alone after failed requests.
struct Pause {
    delay: RetryDelay,
    until: Option<Instant>,
}

impl Default for Pause {
    fn default() -> Self {
        Self { delay: RetryDelay::up_to(LONGEST_RETRY_DELAY), until: None }
    }
}

impl Pause {
    fn lengthen(&mut self) -> Duration {
        let delay = self.delay.take();
        self.until = Some(Instant::now() + delay);
        delay
    }
}

async fn wait_until(time: Option<Instant>) {
    if let Some(time) = time {
        tokio::time::sleep_until(time).await;
    }
}

async fn fetch_facts(access: &FileAccess, filename: &str) -> Result<Option<FileFacts>, String> {
    let metadata = files::fetch_metadata(&access.downloads.connection, filename).await?;
    Ok(metadata.map(|metadata| facts_of(&metadata, access.filament_diameter)))
}

pub(in crate::service) fn facts_of(metadata: &FileMetadata, filament_diameter: f32) -> FileFacts {
    FileFacts {
        size: metadata.size,
        modified: metadata.modified,
        dialect: Dialect::of_slicer(metadata.slicer.as_deref()),
        height: metadata.object_height.map(|height| height as f32),
        layer_height: metadata.layer_height.map(|height| height as f32),
        filament_diameter,
        filament_colors: metadata.filament_colors.iter().map(|color| parse_hex(color)).collect(),
        filename: metadata.filename.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::Receiver;
    use tokio::sync::watch;

    const BLOCK: u64 = 1 << 20;

    fn facts(blocks: u64) -> FileFacts {
        FileFacts {
            filename: "a.gcode".into(),
            size: blocks * BLOCK,
            modified: 1.0,
            dialect: Dialect::Generic,
            height: None,
            layer_height: None,
            filament_diameter: 1.75,
            filament_colors: Vec::new(),
        }
    }

    fn block(number: u64) -> BlockWanted {
        facts(number + 1).block_at(number * BLOCK).unwrap()
    }

    fn supply(blocks: u64) -> (Supply, Receiver<Message>) {
        let (worker, messages) = std::sync::mpsc::channel();
        let (events, _) = tokio::sync::mpsc::unbounded_channel();
        let mut supply = Supply::new(worker, Showcase::new(watch::Sender::new(None)), events);
        supply.filename = Some("a.gcode".into());
        supply.facts = Some(facts(blocks));
        (supply, messages)
    }

    /// The request for the block wanted is answered.
    fn arrive(supply: &mut Supply) {
        let wanted = supply.wanted.clone().expect("a block to load");
        let data = vec![0; wanted.length as usize];
        supply.take(Answer::Block(wanted, Ok(Block { data, rest: None })));
    }

    fn handed_over(messages: &Receiver<Message>) -> Vec<BlockWanted> {
        messages
            .try_iter()
            .filter_map(|message| if let Message::Block(block, _) = message { Some(block) } else { None })
            .collect()
    }

    #[test]
    fn one_block_is_loaded_in_advance_and_handed_over_when_asked_for() {
        let (mut supply, messages) = supply(3);
        assert!(supply.take_note(News::BlockWanted(block(0))));
        arrive(&mut supply);
        assert_eq!(handed_over(&messages), [block(0)]);

        arrive(&mut supply);
        assert_eq!(supply.wanted, None, "no more than one in advance");
        assert_eq!(handed_over(&messages), []);

        assert!(!supply.take_note(News::BlockWanted(block(1))));
        assert_eq!(handed_over(&messages), [block(1)]);
        assert_eq!(supply.wanted, Some(block(2)));
    }

    #[test]
    fn a_block_on_its_way_in_advance_is_not_asked_for_twice() {
        let (mut supply, messages) = supply(2);
        supply.take_note(News::BlockWanted(block(0)));
        arrive(&mut supply);
        messages.try_iter().for_each(drop);

        assert!(!supply.take_note(News::BlockWanted(block(1))), "the request goes on");
        arrive(&mut supply);

        assert_eq!(handed_over(&messages), [block(1)]);
        assert_eq!(supply.wanted, None, "the file ends here");
    }

    #[test]
    fn a_new_round_drops_what_was_loaded_in_advance() {
        let (mut supply, messages) = supply(3);
        supply.take_note(News::BlockWanted(block(0)));
        arrive(&mut supply);
        arrive(&mut supply);
        messages.try_iter().for_each(drop);

        assert!(supply.take_note(News::BlockWanted(block(0))));

        assert!(supply.in_advance.is_none());
        arrive(&mut supply);
        assert_eq!(handed_over(&messages), [block(0)]);
    }

    #[test]
    fn a_changed_file_drops_what_was_loaded_in_advance() {
        let (mut supply, _messages) = supply(3);
        supply.take_note(News::BlockWanted(block(0)));
        arrive(&mut supply);
        arrive(&mut supply);

        supply.take(Answer::Facts(Ok(Some(FileFacts { modified: 2.0, ..facts(3) }))));

        assert!(supply.in_advance.is_none());
        assert_eq!(supply.wanted, None);
    }

    #[test]
    fn an_answer_shorter_than_the_file_has_no_block_after_it() {
        let (mut supply, messages) = supply(3);
        supply.take_note(News::BlockWanted(block(0)));

        supply.take(Answer::Block(block(0), Ok(Block { data: Vec::new(), rest: None })));

        assert_eq!(handed_over(&messages), [block(0)]);
        assert_eq!(supply.wanted, None);
    }
}
