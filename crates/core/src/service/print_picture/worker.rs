//! The one thread that reads the G-code and draws.

use super::archive::PrinterArchive;
use super::quiet;
use super::supply::News;
use crate::domain::print_picture::{
    BlockWanted, FileFacts, Keepsake, PictureOrder, PictureWork, PrintMoment, Recalled, Step,
};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};
use tokio::sync::mpsc::UnboundedSender;

const THREAD_NAME: &str = "print-picture";

/// What the thread is told.
pub(super) enum Message {
    Order(PictureOrder),
    Moment(PrintMoment),
    Facts(String, Option<FileFacts>),
    Block(BlockWanted, Vec<u8>),
}

/// The thread ends when the other end of `messages` or of `news` is gone.
pub(super) fn start(
    messages: Receiver<Message>,
    news: UnboundedSender<News>,
    archive: Option<PrinterArchive>,
) -> std::io::Result<()> {
    let worker = Worker::new(messages, news, archive);
    thread::Builder::new().name(THREAD_NAME.to_owned()).spawn(move || {
        quiet::step_back();
        worker.run();
    })?;
    Ok(())
}

struct Worker {
    work: PictureWork,
    messages: Receiver<Message>,
    news: UnboundedSender<News>,
    archive: Option<PrinterArchive>,
    /// A block is on its way.
    is_loading: bool,
    /// Runs from the first block of a whole part to its last line.
    stopwatch: Option<Stopwatch>,
}

/// The other side is gone; nobody wants pictures any more.
struct Dismissed;

impl Worker {
    fn new(messages: Receiver<Message>, news: UnboundedSender<News>, archive: Option<PrinterArchive>) -> Self {
        let work = if archive.is_some() { PictureWork::with_archive() } else { PictureWork::new() };
        Self { work, messages, news, archive, is_loading: false, stopwatch: None }
    }

    fn run(mut self) {
        let mut is_idle = true;
        while let Ok(now_idle) = self.turn(is_idle) {
            is_idle = now_idle;
        }
    }

    /// Takes in what is new, does one piece of work. True if there was nothing to do.
    fn turn(&mut self, is_idle: bool) -> Result<bool, Dismissed> {
        self.take_messages(is_idle)?;
        let step = self.work.step();
        let is_idle = step == Step::Idle;
        self.pass_on(step)?;
        Ok(is_idle)
    }

    /// Waits for the first message if there is nothing else to do.
    fn take_messages(&mut self, is_idle: bool) -> Result<(), Dismissed> {
        if is_idle {
            let since = Instant::now();
            let message = self.messages.recv().map_err(|_| Dismissed)?;
            if self.is_loading
                && let Some(stopwatch) = &mut self.stopwatch
            {
                stopwatch.loading += since.elapsed();
            }
            self.take(message);
        }
        loop {
            match self.messages.try_recv() {
                Ok(message) => self.take(message),
                Err(TryRecvError::Empty) => return Ok(()),
                Err(TryRecvError::Disconnected) => return Err(Dismissed),
            }
        }
    }

    fn take(&mut self, message: Message) {
        match message {
            Message::Order(order) => self.work.order(Some(order)),
            Message::Moment(moment) => self.work.moment(moment),
            Message::Facts(filename, facts) => self.work.facts(&filename, facts),
            Message::Block(wanted, data) => {
                if let Some(stopwatch) = &mut self.stopwatch {
                    stopwatch.loaded_bytes += data.len();
                }
                self.work.block(&wanted, Some(data));
                // It may have been an earlier block than the one wanted now.
                self.is_loading = self.work.is_waiting_for_block();
            }
        }
    }

    fn pass_on(&mut self, step: Step) -> Result<(), Dismissed> {
        let news = match step {
            Step::Facts(filename) => {
                self.stopwatch = None;
                Some(News::FactsWanted(filename))
            }
            Step::Recall(facts) => {
                self.recall(&facts);
                None
            }
            Step::Keep(keepsake) => self.keep(*keepsake),
            Step::Load(wanted) => {
                self.stopwatch.get_or_insert_with(Stopwatch::start);
                self.is_loading = true;
                Some(News::BlockWanted(wanted))
            }
            Step::Show(picture) => {
                self.stopwatch = None;
                Some(News::Picture(picture))
            }
            Step::Drawn { bytes, layers } => {
                if let Some(stopwatch) = self.stopwatch.take() {
                    stopwatch.log(bytes, layers);
                }
                None
            }
            Step::Worked | Step::Idle => None,
        };
        if let Some(news) = news {
            self.tell(news)?;
        }
        if self.is_loading && !self.work.is_waiting_for_block() {
            self.is_loading = false;
            self.tell(News::BlockUnwanted)?;
        }
        Ok(())
    }

    fn recall(&mut self, facts: &FileFacts) {
        let Some(archive) = &self.archive else { return };
        let since = Instant::now();
        let drawing = archive.drawing(facts);
        match self.work.recalled(drawing.as_deref()) {
            Recalled::Drawing => log::debug!(
                "print picture from the archive: {} bytes, {} ms",
                drawing.map_or(0, |drawing| drawing.len()),
                since.elapsed().as_millis()
            ),
            Recalled::Damaged => {
                log::debug!("a kept print picture cannot be used and is removed");
                archive.discard_drawing(facts);
            }
            Recalled::Extent | Recalled::Nothing => {}
        }
    }

    fn keep(&self, keepsake: Keepsake) -> Option<News> {
        self.archive.as_ref()?.keep(&keepsake);
        Some(News::Portrait(keepsake.facts.filename, keepsake.portrait?.image))
    }

    fn tell(&self, news: News) -> Result<(), Dismissed> {
        self.news.send(news).map_err(|_| Dismissed)
    }
}

/// For the verbose log: what the picture of a whole part costs on this machine.
struct Stopwatch {
    since: Instant,
    /// The part of the time in which the thread had nothing to do but wait for a block.
    loading: Duration,
    /// More than the size of the file if it had to be measured first and was read twice.
    loaded_bytes: usize,
    memory_before: Option<u64>,
}

impl Stopwatch {
    fn start() -> Self {
        Self { since: Instant::now(), loading: Duration::ZERO, loaded_bytes: 0, memory_before: resident_kilobytes() }
    }

    fn log(self, bytes: u64, layers: u32) {
        let kilobytes = |memory: Option<u64>| memory.map_or("unknown".to_owned(), |memory| format!("{memory} kB"));
        log::debug!(
            "print picture of the whole part: {bytes} bytes, {layers} layers, {} ms, {} ms of it waiting, {} bytes loaded, \
             VmRSS {} before, {} after",
            self.since.elapsed().as_millis(),
            self.loading.as_millis(),
            self.loaded_bytes,
            kilobytes(self.memory_before),
            kilobytes(resident_kilobytes()),
        );
    }
}

/// `VmRSS` of the whole program (`proc_pid_status(5)`); `None` where there is no such file.
fn resident_kilobytes() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    status.lines().find_map(|line| line.strip_prefix("VmRSS:")?.split_whitespace().next()?.parse().ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn the_memory_in_use_is_read_from_the_system() {
        assert!(resident_kilobytes().is_some_and(|kilobytes| kilobytes > 0));
    }

    #[test]
    fn the_stopwatch_tells_loading_from_drawing() {
        const LOADING: Duration = Duration::from_millis(30);
        let (messages, received) = std::sync::mpsc::channel();
        let (news, _told) = tokio::sync::mpsc::unbounded_channel();
        let mut worker = Worker::new(received, news, None);
        worker.is_loading = true;
        worker.stopwatch = Some(Stopwatch::start());
        let sender = thread::spawn(move || {
            thread::sleep(LOADING);
            let wanted = BlockWanted { filename: "part.gcode".into(), modified: 1.0, offset: 0, length: 4 };
            messages.send(Message::Block(wanted, vec![0; 4])).unwrap();
            messages
        });

        assert!(worker.take_messages(true).is_ok());

        let stopwatch = worker.stopwatch.as_ref().unwrap();
        assert!(stopwatch.loading >= LOADING / 2, "{:?}", stopwatch.loading);
        assert_eq!(stopwatch.loaded_bytes, 4);
        drop(sender.join());
    }

    #[tokio::test]
    async fn the_thread_ends_when_nobody_talks_to_it_any_more() {
        let (messages, received) = std::sync::mpsc::channel();
        let (news, mut told) = tokio::sync::mpsc::unbounded_channel();
        start(received, news, None).unwrap();

        drop(messages);

        // The thread holds the only sender.
        assert!(told.recv().await.is_none());
    }
}
