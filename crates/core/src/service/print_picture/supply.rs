//! Gets the worker what it needs from Moonraker, one request at a time, and hands its pictures on.

use super::blocks::{self, Block, LoadError, WholeFile};
use super::showcase::Showcase;
use super::worker::Message;
use crate::domain::print_picture::{BlockWanted, FileFacts, PrintPicture};
use crate::service::downloads::Downloads;
use crate::service::retry::RetryDelay;
use crate::sources::gcode_file::Dialect;
use crate::sources::moonraker_server::files::{self, FileMetadata};
use std::pin::Pin;
use std::time::Duration;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::time::Instant;

/// The longest pause after a failed request.
const LONGEST_RETRY_DELAY: Duration = Duration::from_secs(60);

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
    /// `None`: the connection is gone.
    Access(Option<FileAccess>),
    /// Moonraker's list of G-code files changed, or what it knows about them.
    FilesChanged,
}

type Job = Pin<Box<dyn Future<Output = Answer> + Send>>;

enum Answer {
    Facts(Result<Option<FileFacts>, String>),
    Block(BlockWanted, Result<Block, LoadError>),
}

pub(super) struct Supply {
    worker: std::sync::mpsc::Sender<Message>,
    showcase: Showcase,
    access: Option<FileAccess>,
    /// The file the picture is about, with what the worker knows of it.
    filename: Option<String>,
    facts: Option<FileFacts>,
    are_facts_due: bool,
    wanted: Option<BlockWanted>,
    rest: Option<WholeFile>,
    facts_pause: Pause,
    block_pause: Pause,
}

impl Supply {
    pub(super) fn new(worker: std::sync::mpsc::Sender<Message>, showcase: Showcase) -> Self {
        Self {
            worker,
            showcase,
            access: None,
            filename: None,
            facts: None,
            are_facts_due: false,
            wanted: None,
            rest: None,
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
            News::FactsWanted(filename) => {
                self.filename = Some(filename);
                self.facts = None;
                self.are_facts_due = true;
                self.forget_block();
            }
            News::BlockWanted(wanted) => self.wanted = Some(wanted),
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
        Some(Box::pin(async move {
            wait_until(pause).await;
            let block = blocks::load(&access.downloads, &wanted, rest).await;
            Answer::Block(wanted, block)
        }))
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
                self.rest = block.rest;
                self.tell(Message::Block(wanted, block.data));
            }
            Answer::Block(wanted, Err(error)) => {
                // Without metadata any more it is really gone.
                self.are_facts_due |= matches!(error, LoadError::Gone);
                let is_first = self.block_pause.until.is_none();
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
        self.rest = None;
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
    Ok(metadata.map(|metadata| facts_of(metadata, access.filament_diameter)))
}

fn facts_of(metadata: FileMetadata, filament_diameter: f32) -> FileFacts {
    FileFacts {
        size: metadata.size,
        modified: metadata.modified,
        dialect: Dialect::of_slicer(metadata.slicer.as_deref()),
        height: metadata.object_height.map(|height| height as f32),
        layer_height: metadata.layer_height.map(|height| height as f32),
        filament_diameter,
        filename: metadata.filename,
    }
}
