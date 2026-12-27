//! The one thread that reads the G-code and draws.

use super::quiet::{self, Pace};
use super::supply::News;
use crate::domain::print_picture::{BlockWanted, FileFacts, PictureOrder, PictureWork, PrintMoment, Step};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::thread;
use std::time::Instant;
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
pub(super) fn start(messages: Receiver<Message>, news: UnboundedSender<News>) -> std::io::Result<()> {
    let worker = Worker {
        work: PictureWork::new(),
        messages,
        news,
        pace: Pace::default(),
        is_printing: false,
        is_loading: false,
        stopwatch: None,
    };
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
    pace: Pace,
    is_printing: bool,
    /// A block is on its way.
    is_loading: bool,
    /// Runs from the first block of a whole part to its last line.
    stopwatch: Option<Stopwatch>,
}

/// The other side is gone; nobody wants pictures any more.
struct Dismissed;

impl Worker {
    fn run(mut self) {
        let mut is_idle = true;
        while let Ok(now_idle) = self.turn(is_idle) {
            is_idle = now_idle;
        }
    }

    /// Takes in what is new, does one piece of work and rests. True if there was nothing to do.
    fn turn(&mut self, is_idle: bool) -> Result<bool, Dismissed> {
        self.take_messages(is_idle)?;
        let started = Instant::now();
        let step = self.work.step();
        let rest = self.pace.rest_after(started.elapsed(), self.is_printing);
        let is_idle = step == Step::Idle;
        self.pass_on(step)?;
        if !rest.is_zero() {
            thread::sleep(rest);
        }
        Ok(is_idle)
    }

    /// Waits for the first message if there is nothing else to do.
    fn take_messages(&mut self, is_idle: bool) -> Result<(), Dismissed> {
        if is_idle {
            let since = Instant::now();
            let message = self.messages.recv().map_err(|_| Dismissed)?;
            self.pace.waited(since.elapsed());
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
            Message::Moment(moment) => {
                self.is_printing = moment.state.is_active();
                self.work.moment(moment);
            }
            Message::Facts(filename, facts) => self.work.facts(&filename, facts),
            Message::Block(wanted, data) => {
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

    fn tell(&self, news: News) -> Result<(), Dismissed> {
        self.news.send(news).map_err(|_| Dismissed)
    }
}

/// For the verbose log: what the picture of a whole part costs on this machine.
struct Stopwatch {
    since: Instant,
    memory_before: Option<u64>,
}

impl Stopwatch {
    fn start() -> Self {
        Self { since: Instant::now(), memory_before: resident_kilobytes() }
    }

    fn log(self, bytes: u64, layers: u32) {
        let kilobytes = |memory: Option<u64>| memory.map_or("unknown".to_owned(), |memory| format!("{memory} kB"));
        log::debug!(
            "print picture of the whole part: {bytes} bytes, {layers} layers, {} ms, VmRSS {} before, {} after",
            self.since.elapsed().as_millis(),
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

    #[tokio::test]
    async fn the_thread_ends_when_nobody_talks_to_it_any_more() {
        let (messages, received) = std::sync::mpsc::channel();
        let (news, mut told) = tokio::sync::mpsc::unbounded_channel();
        start(received, news).unwrap();

        drop(messages);

        // The thread holds the only sender.
        assert!(told.recv().await.is_none());
    }
}
