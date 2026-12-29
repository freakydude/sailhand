//! The print picture from the service, drawn from the G-code the fake Moonraker serves.

use crate::common::{fast_config, serve_fake};
use fake_moonraker::access::AccessConfig;
use fake_moonraker::server::{Fake, ServerConfig};
use sailhand_core::domain::print_picture::{
    AheadFile, Covered, PictureOrder, PicturePlace, PixelSize, PrintPicture, ToolColour,
};
use sailhand_core::service::{PictureArchive, ServiceFiles};
use sailhand_core::settings::SavedPrinter;
use sailhand_core::sources::klipper::{Bed, BedPoint, KlippyState, PrintState};
use sailhand_core::{
    Command, ConnectionState, CredentialStore, Endpoint, Event, PrinterService, Query, ServiceChannels, Snapshot,
};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tempfile::TempDir;
use tokio::time::{sleep, timeout};

/// Two blocks long. It names no outlines, so a first round over the file measures it and a second one draws.
const LONG_FILE: &str = "long_job.gcode";
/// Shorter than one block and with outlines: read once.
const SHORT_FILE: &str = "benchy.gcode";
/// Shorter than one block and without outlines: read twice.
const OTHER_FILE: &str = "calibration_cube.gcode";
/// Moonraker has not read it yet.
const UNREAD_FILE: &str = "unread.gcode";
const BLOCK: u64 = 1 << 20;
/// More bytes than any block has: the answer stays whole.
const UNCUT: usize = usize::MAX;
/// Longer than in the other tests: the pictures come from a thread that only computes when no other one wants to.
const WAIT_LIMIT: Duration = Duration::from_mins(1);
/// The first pause after a failed request.
const FIRST_PAUSE: Duration = Duration::from_secs(2);
/// Long enough for a picture that must not come.
const A_WHILE: Duration = Duration::from_millis(500);

struct Stage {
    fake: Fake,
    service: PrinterService,
    channels: ServiceChannels,
}

impl Stage {
    async fn new() -> Self {
        Self::with(fast_config()).await
    }

    async fn with(config: ServerConfig) -> Self {
        let fake = Fake::new(config);
        let endpoint = endpoint_of(&fake).await;
        let runtime = tokio::runtime::Handle::current();
        let (service, channels) = PrinterService::start(&runtime, endpoint, CredentialStore::in_memory());
        Self { fake, service, channels }
    }

    /// Waits for the picture to change to one that `matches`; the ones before it do not matter.
    async fn picture(&mut self, matches: impl Fn(Option<&PrintPicture>) -> bool) -> Option<PrintPicture> {
        let changed = async {
            loop {
                self.channels.pictures.changed().await.expect("service stopped");
                let picture = self.channels.pictures.borrow_and_update().clone();
                if matches(picture.as_ref()) {
                    return picture;
                }
            }
        };
        timeout(WAIT_LIMIT, changed).await.expect("no such picture in time")
    }

    async fn picture_of(&mut self, filename: &str) -> PrintPicture {
        self.picture(|picture| picture.is_some_and(|picture| picture.filename == filename)).await.unwrap()
    }

    async fn no_picture_comes(&mut self) {
        sleep(A_WHILE).await;
        assert!(!self.channels.pictures.has_changed().unwrap(), "a picture nobody expects");
    }

    async fn snapshot(&mut self, matches: impl Fn(&Snapshot) -> bool) {
        let reached = self.channels.snapshots.wait_for(|snapshot| matches(snapshot));
        timeout(WAIT_LIMIT, reached).await.expect("condition not reached in time").expect("service stopped");
    }

    /// Offsets of the requests so far, of the one file asked for.
    fn offsets(&self) -> Vec<u64> {
        let start = |range: &str| range.strip_prefix("bytes=")?.split('-').next()?.parse().ok();
        self.fake.downloads().iter().map(|download| start(download.range.as_deref().unwrap()).unwrap()).collect()
    }

    async fn requests(&self, count: usize) {
        let enough = async {
            while self.fake.downloads().len() < count {
                sleep(Duration::from_millis(5)).await;
            }
        };
        timeout(WAIT_LIMIT, enough).await.expect("not enough requests in time");
    }

    /// Prepares the long file and lets the connection break in the middle of its second block.
    async fn cut_in_the_second_block(&self) {
        self.fake.cut_next_download(UNCUT);
        self.fake.cut_next_download(1000);
        self.service.set_print_picture(prepared(LONG_FILE));
        self.requests(2).await;
        // The answer breaks off a little after its start.
        sleep(Duration::from_millis(200)).await;
    }
}

async fn endpoint_of(fake: &Fake) -> Endpoint {
    Endpoint::parse(&serve_fake(fake).await.to_string()).unwrap()
}

fn order(prepared: Option<&str>) -> Option<PictureOrder> {
    Some(PictureOrder {
        place: PicturePlace { size: PixelSize { width: 217, height: 217 }, covered: Covered::default() },
        prepared: prepared.map(str::to_owned),
        tool_colours: Vec::new(),
        bed: None,
        ahead: Vec::new(),
        is_ahead_resting: false,
    })
}

fn prepared(filename: &str) -> Option<PictureOrder> {
    order(Some(filename))
}

fn is_ready(snapshot: &Snapshot) -> bool {
    snapshot.connection == ConnectionState::Connected && snapshot.status.klippy_state == KlippyState::Ready
}

fn drawn_pixels(picture: &PrintPicture) -> usize {
    picture.image.pixels.chunks(4).filter(|pixel| pixel[3] > 0).count()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_prepared_file_gets_one_picture() {
    let mut stage = Stage::new().await;
    stage.service.set_print_picture(prepared(LONG_FILE));

    let picture = stage.picture_of(LONG_FILE).await;

    assert_eq!((picture.image.width, picture.image.height), (217, 217));
    assert!(drawn_pixels(&picture) > 0);
    stage.no_picture_comes().await;
    assert_eq!(stage.offsets(), [0, BLOCK, 0, BLOCK]);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_picture_grows_with_the_print_and_ends_with_the_whole_part() {
    let mut stage = Stage::new().await;
    stage.service.set_print_picture(order(None));
    stage.snapshot(is_ready).await;
    stage.service.send(Command::StartPrint { filename: SHORT_FILE.into() });

    let first = stage.picture_of(SHORT_FILE).await;
    let mut last = first.clone();
    for _ in 0..5 {
        let next = stage.picture_of(SHORT_FILE).await;
        assert_ne!(next, last);
        last = next;
    }
    assert!(drawn_pixels(&last) > drawn_pixels(&first));

    stage.snapshot(|snapshot| snapshot.status.job.state == PrintState::Complete).await;
    // Nobody drew the whole part before the print, so the file is read once more.
    stage.requests(2).await;
    // The last live picture came before this request.
    stage.channels.pictures.mark_unchanged();
    stage.picture_of(SHORT_FILE).await;
    stage.no_picture_comes().await;
    assert_eq!(stage.offsets(), [0, 0]);
}

#[tokio::test(flavor = "multi_thread")]
async fn every_block_comes_with_a_token_of_its_own() {
    let access = Some(AccessConfig::new("test", "secret"));
    let mut stage = Stage::with(ServerConfig { access, ..fast_config() }).await;
    stage.service.set_print_picture(prepared(LONG_FILE));
    stage.snapshot(|snapshot| snapshot.connection == ConnectionState::LoginRequired).await;
    stage.service.log_in("test", "secret");

    stage.picture_of(LONG_FILE).await;

    let mut tokens: Vec<String> = stage.fake.downloads().into_iter().map(|load| load.token.expect("a token")).collect();
    assert_eq!(tokens.len(), 4);
    tokens.sort();
    tokens.dedup();
    assert_eq!(tokens.len(), 4, "{tokens:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_ignores_ranges_sends_the_file_once_per_round() {
    let mut in_parts = Stage::new().await;
    let mut at_once = Stage::with(ServerConfig { ignore_ranges: true, ..fast_config() }).await;
    in_parts.service.set_print_picture(prepared(LONG_FILE));
    at_once.service.set_print_picture(prepared(LONG_FILE));

    let picture = at_once.picture_of(LONG_FILE).await;

    assert_eq!(picture, in_parts.picture_of(LONG_FILE).await);
    assert_eq!(at_once.offsets(), [0, 0]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_ignores_ranges_is_read_from_the_start_after_a_break() {
    const IN_THE_SECOND_BLOCK: u32 = 1_500_000;
    let mut stage = Stage::with(ServerConfig { ignore_ranges: true, ..fast_config() }).await;
    stage.fake.cut_next_download(IN_THE_SECOND_BLOCK as usize);
    stage.service.set_print_picture(prepared(LONG_FILE));

    let picture = stage.picture_of(LONG_FILE).await;

    // Asked for the rest, it sends everything again; what is there already is skipped.
    assert_eq!(stage.offsets(), [0, IN_THE_SECOND_BLOCK.into(), 0]);
    let mut unbroken = Stage::new().await;
    unbroken.service.set_print_picture(prepared(LONG_FILE));
    assert_eq!(picture, unbroken.picture_of(LONG_FILE).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn without_an_order_no_file_is_asked_for() {
    let mut stage = Stage::new().await;
    stage.snapshot(is_ready).await;
    stage.service.send(Command::StartPrint { filename: LONG_FILE.into() });
    stage.snapshot(|snapshot| snapshot.status.job.file_position > 0).await;
    stage.no_picture_comes().await;
    assert_eq!(stage.fake.downloads(), []);

    // Switched on in the middle of the print, and off again.
    stage.service.set_print_picture(order(None));
    stage.picture_of(LONG_FILE).await;
    stage.service.set_print_picture(None);
    stage.picture(|picture| picture.is_none()).await;
    let requests = stage.fake.downloads().len();
    stage.no_picture_comes().await;
    assert_eq!(stage.fake.downloads().len(), requests);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_uploaded_again_is_read_again() {
    let mut stage = Stage::new().await;
    stage.service.set_print_picture(prepared(SHORT_FILE));
    let old = stage.picture_of(SHORT_FILE).await;

    stage.fake.rewrite_file(SHORT_FILE, OTHER_FILE);

    let new = stage.picture_of(SHORT_FILE).await;
    assert_ne!(new.image, old.image);
    stage.service.set_print_picture(prepared(OTHER_FILE));
    assert_eq!(stage.picture_of(OTHER_FILE).await.image, new.image);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_uploaded_again_while_it_is_read_starts_over() {
    let mut stage = Stage::new().await;
    stage.cut_in_the_second_block().await;

    stage.fake.rewrite_file(LONG_FILE, OTHER_FILE);

    let picture = stage.picture_of(LONG_FILE).await;
    assert_eq!(stage.offsets(), [0, BLOCK, 0, 0]);
    stage.service.set_print_picture(prepared(OTHER_FILE));
    assert_eq!(stage.picture_of(OTHER_FILE).await.image, picture.image);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deleted_file_loses_its_picture() {
    let mut stage = Stage::new().await;
    stage.service.set_print_picture(prepared(SHORT_FILE));
    stage.picture_of(SHORT_FILE).await;

    stage.service.send(Command::DeleteFile { path: SHORT_FILE.into() });

    assert_eq!(stage.picture(|_| true).await, None);
    stage.no_picture_comes().await;
    assert_eq!(stage.offsets(), [0]);
}

#[tokio::test(flavor = "multi_thread")]
async fn without_progress_a_block_is_asked_for_once_per_longer_pause() {
    let mut stage = Stage::new().await;
    stage.fake.cut_next_download(UNCUT);
    stage.fake.cut_next_download(0);
    stage.fake.cut_next_download(0);
    stage.service.set_print_picture(prepared(LONG_FILE));
    stage.requests(2).await;

    let since = Instant::now();
    stage.requests(3).await;
    assert!(since.elapsed() > FIRST_PAUSE / 2, "asked again after {:?}", since.elapsed());
    let since = Instant::now();
    stage.picture_of(LONG_FILE).await;

    assert!(since.elapsed() > FIRST_PAUSE * 3 / 2, "the second pause is longer: {:?}", since.elapsed());
    assert_eq!(stage.offsets(), [0, BLOCK, BLOCK, BLOCK, 0, BLOCK]);
}

/// A line that breaks more often than a block takes would never get one otherwise.
#[tokio::test(flavor = "multi_thread")]
async fn after_a_break_a_block_goes_on_where_it_broke_off_and_the_pause_stays_short() {
    let mut stage = Stage::new().await;
    stage.cut_in_the_second_block().await;
    stage.fake.cut_next_download(1000);
    stage.requests(3).await;

    let since = Instant::now();
    let picture = stage.picture_of(LONG_FILE).await;

    assert!(since.elapsed() < FIRST_PAUSE * 3 / 2, "the pause got longer: {:?}", since.elapsed());
    assert_eq!(stage.offsets(), [0, BLOCK, BLOCK + 1000, BLOCK + 2000, 0, BLOCK]);
    let mut unbroken = Stage::new().await;
    unbroken.service.set_print_picture(prepared(LONG_FILE));
    assert_eq!(picture, unbroken.picture_of(LONG_FILE).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn after_a_reconnect_the_file_is_read_on_where_it_was() {
    let mut stage = Stage::new().await;
    stage.cut_in_the_second_block().await;

    stage.service.reconnect();

    stage.picture_of(LONG_FILE).await;
    assert_eq!(stage.offsets(), [0, BLOCK, BLOCK + 1000, 0, BLOCK]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_half_read_from_another_printer_is_forgotten() {
    let mut stage = Stage::new().await;
    let other = Fake::new(fast_config());
    let endpoint = endpoint_of(&other).await;
    stage.cut_in_the_second_block().await;

    stage.service.connect_to(endpoint.clone());

    stage.snapshot(|snapshot| snapshot.endpoint == endpoint.display() && is_ready(snapshot)).await;
    sleep(FIRST_PAUSE).await;
    stage.no_picture_comes().await;
    assert_eq!(stage.offsets(), [0, BLOCK], "nothing more from the first printer");
    assert_eq!(other.downloads(), []);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_picture_of_another_printer_goes_at_once() {
    let mut stage = Stage::new().await;
    let other = Fake::new(fast_config());
    // It has another file under the same name.
    other.rewrite_file(SHORT_FILE, OTHER_FILE);
    let endpoint = endpoint_of(&other).await;
    stage.service.set_print_picture(prepared(SHORT_FILE));
    let old = stage.picture_of(SHORT_FILE).await;

    stage.service.connect_to(endpoint);

    assert_eq!(stage.picture(|_| true).await, None);
    stage.no_picture_comes().await;
    stage.service.set_print_picture(prepared(SHORT_FILE));
    assert_ne!(stage.picture_of(SHORT_FILE).await.image, old.image);
    assert_eq!(other.downloads().len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_moonraker_has_not_read_yet_is_waited_for() {
    let mut stage = Stage::new().await;
    stage.service.set_print_picture(prepared(UNREAD_FILE));
    stage.snapshot(is_ready).await;
    stage.no_picture_comes().await;
    assert_eq!(stage.fake.downloads(), []);

    // A processor changed it meanwhile, so it has another size.
    stage.fake.rewrite_file(UNREAD_FILE, OTHER_FILE);

    stage.picture_of(UNREAD_FILE).await;
    stage.no_picture_comes().await;
    assert_eq!(stage.offsets(), [0, 0]);
}

/// A service that keeps its pictures in `folder`, as after a start of the program.
async fn keeping(fake: &Fake, endpoint: &Endpoint, folder: &Path, limit: u64) -> Stage {
    let files =
        ServiceFiles { pictures: Some(PictureArchive::new(folder.to_owned(), limit, &[])), ..ServiceFiles::default() };
    let runtime = tokio::runtime::Handle::current();
    let (service, channels) =
        PrinterService::start_with_files(&runtime, endpoint.clone(), CredentialStore::in_memory(), files);
    let mut stage = Stage { fake: fake.clone(), service, channels };
    stage.snapshot(is_ready).await;
    stage
}

const ROOM: u64 = 50_000_000;

/// All files below the folder.
fn kept_files(folder: &Path) -> Vec<PathBuf> {
    let children = |folder: &Path| {
        let entries = std::fs::read_dir(folder).into_iter().flatten();
        entries.map(|entry| entry.unwrap().path()).collect::<Vec<_>>()
    };
    children(folder).iter().flat_map(|printer| children(printer)).collect()
}

impl Stage {
    async fn event<T>(&mut self, pick: impl Fn(Event) -> Option<T>) -> T {
        let found = async {
            loop {
                if let Some(found) = pick(self.channels.events.recv().await.expect("service stopped")) {
                    return found;
                }
            }
        };
        timeout(WAIT_LIMIT, found).await.expect("no such event in time")
    }

    /// Whether the next picture of the file for the lists is an own one.
    async fn is_next_thumbnail_own(&mut self, wanted: &str) -> bool {
        self.event(|event| match event {
            Event::Thumbnail { filename, is_own, .. } if filename == wanted => Some(is_own),
            _ => None,
        })
        .await
    }

    async fn is_listed_with_own(&mut self, filename: &str) -> bool {
        self.service.query(Query::FileDetails { filename: filename.into() });
        self.is_next_thumbnail_own(filename).await
    }

    /// Draws the file and waits until it is kept.
    async fn draw(&mut self, filename: &str) -> PrintPicture {
        self.service.set_print_picture(prepared(filename));
        let picture = self.picture_of(filename).await;
        assert!(self.is_next_thumbnail_own(filename).await);
        picture
    }

    async fn files_kept(&self, folder: &Path, count: usize) {
        let reached = async {
            while kept_files(folder).len() != count {
                sleep(Duration::from_millis(5)).await;
            }
        };
        let is_reached = timeout(WAIT_LIMIT, reached).await.is_ok();
        assert!(is_reached, "{:?}", kept_files(folder));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn after_a_restart_a_file_is_shown_with_another_spool_and_without_a_request() {
    let folder = TempDir::new().unwrap();
    let fake = Fake::new(fast_config());
    let endpoint = endpoint_of(&fake).await;
    let mut stage = keeping(&fake, &endpoint, folder.path(), ROOM).await;
    let before = stage.draw(OTHER_FILE).await;
    let requests = fake.downloads().len();
    drop(stage);

    let mut stage = keeping(&fake, &endpoint, folder.path(), ROOM).await;
    let yellow = vec![ToolColour::Loaded([0xFF, 0xEB, 0x31, 0xFF])];
    stage.service.set_print_picture(Some(PictureOrder { tool_colours: yellow, ..prepared(OTHER_FILE).unwrap() }));
    let picture = stage.picture_of(OTHER_FILE).await;

    assert_eq!(fake.downloads().len(), requests);
    assert_eq!(drawn_pixels(&picture), drawn_pixels(&before));
    assert_ne!(picture, before);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_lists_show_the_own_picture_where_there_is_one_and_the_setting_allows_it() {
    let folder = TempDir::new().unwrap();
    let fake = Fake::new(fast_config());
    let mut stage = keeping(&fake, &endpoint_of(&fake).await, folder.path(), ROOM).await;
    assert!(!stage.is_listed_with_own(SHORT_FILE).await);

    stage.draw(SHORT_FILE).await;
    assert!(stage.is_listed_with_own(SHORT_FILE).await);

    stage.service.show_own_pictures(false);
    assert!(!stage.is_listed_with_own(SHORT_FILE).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn files_in_sight_get_their_own_picture_without_being_prepared() {
    let folder = TempDir::new().unwrap();
    let fake = Fake::new(fast_config());
    let mut stage = keeping(&fake, &endpoint_of(&fake).await, folder.path(), ROOM).await;
    stage.service.query(Query::Files);
    let files = stage.event(|event| if let Event::Files(files) = event { Some(files) } else { None }).await;
    let ahead_of = |name: &str| {
        let file = files.iter().find(|file| file.path == name).unwrap();
        AheadFile { filename: file.path.clone(), modified: file.modified }
    };
    let bed = Bed { min: BedPoint { x: 0.0, y: 0.0 }, max: BedPoint { x: 235.0, y: 235.0 } };
    let in_sight = PictureOrder {
        bed: Some(bed),
        ahead: vec![ahead_of(SHORT_FILE), ahead_of(OTHER_FILE)],
        ..order(None).unwrap()
    };

    stage.service.set_print_picture(Some(PictureOrder { is_ahead_resting: true, ..in_sight.clone() }));
    stage.no_picture_comes().await;
    assert_eq!(fake.downloads(), []);

    stage.service.set_print_picture(Some(in_sight));
    assert!(stage.is_next_thumbnail_own(SHORT_FILE).await);
    assert!(stage.is_next_thumbnail_own(OTHER_FILE).await);
    stage.files_kept(folder.path(), 4).await;
    assert!(stage.channels.pictures.borrow().is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deleted_or_changed_file_takes_its_pictures_with_it() {
    let folder = TempDir::new().unwrap();
    let fake = Fake::new(fast_config());
    let mut stage = keeping(&fake, &endpoint_of(&fake).await, folder.path(), ROOM).await;
    stage.draw(SHORT_FILE).await;
    stage.draw(OTHER_FILE).await;
    stage.files_kept(folder.path(), 4).await;

    // Nobody looks at the files that change.
    stage.service.set_print_picture(order(None));
    stage.service.send(Command::DeleteFile { path: SHORT_FILE.into() });
    stage.files_kept(folder.path(), 2).await;
    fake.rewrite_file(OTHER_FILE, LONG_FILE);
    stage.files_kept(folder.path(), 0).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_same_file_on_another_printer_stays() {
    let folder = TempDir::new().unwrap();
    let [first, second] = [Fake::new(fast_config()), Fake::new(fast_config())];
    let mut stage = keeping(&first, &endpoint_of(&first).await, folder.path(), ROOM).await;
    stage.draw(SHORT_FILE).await;
    let other = endpoint_of(&second).await;
    stage.service.connect_to(other.clone());
    stage.snapshot(|snapshot| snapshot.endpoint == other.display() && is_ready(snapshot)).await;
    stage.draw(SHORT_FILE).await;
    stage.files_kept(folder.path(), 4).await;

    stage.service.send(Command::DeleteFile { path: SHORT_FILE.into() });
    stage.files_kept(folder.path(), 2).await;
    sleep(A_WHILE).await;
    assert_eq!(kept_files(folder.path()).len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_damaged_file_is_drawn_again() {
    let folder = TempDir::new().unwrap();
    let fake = Fake::new(fast_config());
    let endpoint = endpoint_of(&fake).await;
    let mut stage = keeping(&fake, &endpoint, folder.path(), ROOM).await;
    let before = stage.draw(SHORT_FILE).await;
    let requests = fake.downloads().len();
    drop(stage);
    for path in kept_files(folder.path()) {
        std::fs::write(path, "damaged").unwrap();
    }

    let mut stage = keeping(&fake, &endpoint, folder.path(), ROOM).await;
    assert!(!stage.is_listed_with_own(SHORT_FILE).await);
    assert_eq!(stage.draw(SHORT_FILE).await, before);
    assert!(fake.downloads().len() > requests);
    assert!(stage.is_listed_with_own(SHORT_FILE).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn without_room_nothing_is_kept_and_what_was_goes() {
    let folder = TempDir::new().unwrap();
    let fake = Fake::new(fast_config());
    let endpoint = endpoint_of(&fake).await;
    let mut stage = keeping(&fake, &endpoint, folder.path(), ROOM).await;
    stage.draw(SHORT_FILE).await;
    drop(stage);

    let mut stage = keeping(&fake, &endpoint, folder.path(), 0).await;
    stage.files_kept(folder.path(), 0).await;
    stage.service.set_print_picture(prepared(SHORT_FILE));
    stage.picture_of(SHORT_FILE).await;
    sleep(A_WHILE).await;
    assert_eq!(kept_files(folder.path()), Vec::<PathBuf>::new());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_printer_no_longer_saved_takes_its_pictures_with_it() {
    let folder = TempDir::new().unwrap();
    let fake = Fake::new(fast_config());
    let endpoint = endpoint_of(&fake).await;
    let mut stage = keeping(&fake, &endpoint, folder.path(), ROOM).await;
    stage.service.know_printers(&[SavedPrinter { address: endpoint.display(), ..SavedPrinter::default() }]);
    stage.draw(SHORT_FILE).await;

    stage.service.know_printers(&[]);
    stage.files_kept(folder.path(), 0).await;
}
