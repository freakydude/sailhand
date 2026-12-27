//! Headless application session: the real UI bindings on a software-rendered window, driven step by step.

use crate::Options;
use sailhand::backlight_controller::BacklightController;
use sailhand::display::{DESIGN_HEIGHT, DESIGN_WIDTH};
use sailhand::network_controller::NetworkController;
use sailhand::presenter::Presenter;
use sailhand::printers_controller::{PrinterBridges, PrintersController};
use sailhand::settings_controller::{Bridges, SettingsController};
use sailhand::update_dialog::UpdateDialogController;
use sailhand::{Actions, AppWindow, Navigation, Page, Place, Printer, RoutinesTab, UiSettings, actions};
use sailhand_core::backlight::{BacklightBackend, BacklightService, BacklightState};
use sailhand_core::network::{NetworkBackend, NetworkChannels, NetworkService};
use sailhand_core::printers::{DiscoveryBackend, DiscoveryService, DiscoveryState};
use sailhand_core::settings::{Settings, SettingsFile, SettingsStore};
use sailhand_core::sources::klipper::{KlippyState, PrintState};
use sailhand_core::{ConnectionState, CredentialStore, Endpoint, PrinterService, ServiceChannels, Snapshot};
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter};
use slint::platform::{PointerEventButton, WindowEvent};
use slint::{ComponentHandle, Image, LogicalPosition, Model, PhysicalSize, Rgb8Pixel};
use std::rc::Rc;
use std::time::{Duration, Instant};

const WAIT_LIMIT: Duration = Duration::from_secs(20);
/// A dialog with its dim layer changes more than this share of the picture; live values (status bar, chart) far less
/// (measured 2026-12-22: 1.3 % in the Heaters helper).
const DIALOG_CHANGED_SHARE: f32 = 0.2;
const LIVE_CHANGED_SHARE: f32 = 0.05;
/// Time for Slint and the services to settle before a picture is taken.
const SETTLE_TIME: Duration = Duration::from_millis(200);
/// The time of day every picture shows.
const FROZEN_CLOCK: &str = "12:00";
/// Replies to a query count as complete after this long without another one.
const QUIET_TIME: Duration = Duration::from_millis(300);

struct SnapshotPlatform {
    window: Rc<MinimalSoftwareWindow>,
    start: Instant,
}

impl Platform for SnapshotPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.window.clone())
    }

    fn duration_since_start(&self) -> Duration {
        self.start.elapsed()
    }
}

pub struct Session {
    pub window: AppWindow,
    pub presenter: Rc<Presenter>,
    pub service: PrinterService,
    pub network: Rc<NetworkController>,
    pub network_service: NetworkService,
    pub backlight: Rc<BacklightController>,
    pub printers: Rc<PrintersController>,
    _update_dialog: Rc<UpdateDialogController>,
    platform_window: Rc<MinimalSoftwareWindow>,
    channels: ServiceChannels,
    network_channels: NetworkChannels,
    backlight_states: tokio::sync::watch::Receiver<BacklightState>,
    discovery_states: tokio::sync::watch::Receiver<DiscoveryState>,
    options: Options,
    count: usize,
    picture_arrived: Instant,
    _runtime: tokio::runtime::Runtime,
}

impl Session {
    /// Builds the window with the same bridges as the app, connected to Moonraker and simulated networks.
    pub fn start(options: Options) -> Result<Self, String> {
        std::fs::create_dir_all(&options.out).map_err(|error| error.to_string())?;
        let platform_window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        slint::platform::set_platform(Box::new(SnapshotPlatform {
            window: platform_window.clone(),
            start: Instant::now(),
        }))
        .map_err(|error| format!("{error:?}"))?;

        let endpoint = Endpoint::parse(&options.moonraker).map_err(|error| error.to_string())?;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .map_err(|error| error.to_string())?;
        let window = AppWindow::new().map_err(|error| error.to_string())?;
        window.window().set_size(PhysicalSize::new(options.width, options.height));
        window.show().map_err(|error| error.to_string())?;
        if options.fit {
            sailhand::display::apply_fit(window.window());
        }

        let (service, channels) =
            PrinterService::start(runtime.handle(), endpoint.clone(), CredentialStore::in_memory());
        let presenter = Presenter::new(&window, service.clone());
        let (network_service, network_channels) = NetworkService::start(runtime.handle(), NetworkBackend::Simulated);
        let network = NetworkController::bind(
            &window,
            network_service.clone(),
            service.clone(),
            presenter.clone(),
            &endpoint,
            true,
        );
        let (backlight_service, backlight_states) =
            BacklightService::start(runtime.handle(), BacklightBackend::Simulated, &Settings::default().backlight);
        let backlight = BacklightController::bind(&window, backlight_service.clone(), &presenter);
        let store = SettingsStore::new(options.out.join("snapshot-settings.conf"));
        let settings = SettingsController::bind(
            &window,
            SettingsFile::new(store, snapshot_settings(&endpoint)),
            snapshot_settings(&endpoint),
            &endpoint,
            Bridges {
                service: service.clone(),
                presenter: presenter.clone(),
                network: network.clone(),
                backlight: backlight_service,
            },
        );
        let (discovery, discovery_states) = DiscoveryService::start(runtime.handle(), DiscoveryBackend::Simulated);
        let printers = PrintersController::bind(
            &window,
            PrinterBridges {
                settings: settings.clone(),
                discovery,
                credentials: CredentialStore::in_memory(),
                presenter: presenter.clone(),
            },
        );
        actions::bind(&window, &service, &presenter, &settings);
        let update_dialog = UpdateDialogController::bind(&window, runtime.handle(), presenter.clone());

        Ok(Self {
            window,
            presenter,
            service,
            network,
            network_service,
            backlight,
            printers,
            _update_dialog: update_dialog,
            platform_window,
            channels,
            network_channels,
            backlight_states,
            discovery_states,
            options,
            count: 0,
            picture_arrived: Instant::now(),
            _runtime: runtime,
        })
    }

    /// Transfers pending snapshots and events, as the event loop otherwise does.
    pub fn pump(&mut self, duration: Duration) {
        let deadline = Instant::now() + duration;
        loop {
            self.transfer();
            if Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Pumps until the replies to queries (files, spools, history, network) have arrived: no event for a short while,
    /// at most `limit`. The status snapshots keep coming all the time and do not count.
    pub fn settle_replies(&mut self, limit: Duration) {
        let deadline = Instant::now() + limit;
        let mut last_reply = Instant::now();
        while Instant::now() < deadline && last_reply.elapsed() < QUIET_TIME {
            if self.transfer() {
                last_reply = Instant::now();
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// One round of the event loop; true if an event or a network state arrived.
    fn transfer(&mut self) -> bool {
        let mut replied = false;
        if self.channels.snapshots.has_changed().unwrap_or(false) {
            let snapshot = self.channels.snapshots.borrow_and_update().clone();
            self.presenter.apply_snapshot(&snapshot);
        }
        if self.channels.pictures.has_changed().unwrap_or(false) {
            let picture = self.channels.pictures.borrow_and_update().clone();
            self.presenter.apply_print_picture(picture.as_ref());
            self.picture_arrived = Instant::now();
        }
        while let Ok(event) = self.channels.events.try_recv() {
            self.presenter.handle_event(event);
            replied = true;
        }
        if self.network_channels.states.has_changed().unwrap_or(false) {
            let state = self.network_channels.states.borrow_and_update().clone();
            self.network.apply_state(state);
            replied = true;
        }
        if self.backlight_states.has_changed().unwrap_or(false) {
            let state = self.backlight_states.borrow_and_update().clone();
            self.backlight.apply_state(&state);
        }
        if self.discovery_states.has_changed().unwrap_or(false) {
            let state = self.discovery_states.borrow_and_update().clone();
            self.printers.apply_discovery(state);
        }
        while let Ok(notice) = self.network_channels.notices.try_recv() {
            self.network.show_notice(&notice);
            replied = true;
        }
        slint::platform::update_timers_and_animations();
        replied
    }

    pub fn wait_until(&mut self, what: &str, condition: impl Fn(&Snapshot) -> bool) -> Result<(), String> {
        self.wait_until_for(what, WAIT_LIMIT, condition)
    }

    pub fn wait_until_for(
        &mut self,
        what: &str,
        limit: Duration,
        condition: impl Fn(&Snapshot) -> bool,
    ) -> Result<(), String> {
        self.wait_for(what, limit, |session| condition(&session.presenter.snapshot()))
    }

    /// Pumps until `done` holds for the session (its window or snapshot), at most `limit`.
    pub fn wait_for(&mut self, what: &str, limit: Duration, done: impl Fn(&Self) -> bool) -> Result<(), String> {
        let deadline = Instant::now() + limit;
        while !done(self) {
            if Instant::now() > deadline {
                return Err(format!("timed out waiting for {what}"));
            }
            self.pump(Duration::from_millis(50));
        }
        Ok(())
    }

    /// The print picture the UI shows.
    pub fn print_picture(&self) -> Image {
        self.window.global::<Printer>().get_print_picture()
    }

    /// Waits for an own print picture other than `before`: after a print started again the old one stays until then.
    pub fn wait_for_new_picture(&mut self, before: &Image) -> Result<(), String> {
        self.wait_for("a new print picture", WAIT_LIMIT, |session| {
            session.window.global::<Printer>().get_has_print_picture() && session.print_picture() != *before
        })
    }

    /// The print page with a prepared file or a job shows the print's own picture once that is drawn. Unless the print
    /// goes on, it also waits until no newer one follows, so that no capture depends on how fast it is drawn.
    fn await_print_picture(&mut self) -> Result<(), String> {
        let navigation = self.window.global::<Navigation>();
        let is_on_screen = navigation.get_page() == Page::Print && !navigation.get_files_open();
        if !is_on_screen || !self.window.global::<UiSettings>().get_live_print_picture() {
            return Ok(());
        }
        let snapshot = self.presenter.snapshot();
        let is_ready =
            snapshot.connection == ConnectionState::Connected && snapshot.status.klippy_state == KlippyState::Ready;
        let job = &snapshot.status.job;
        let has_job = job.state != PrintState::Standby && !job.filename.is_empty();
        let is_prepared = !self.window.global::<Printer>().get_prepared_path().is_empty();
        if !is_ready || !(has_job || is_prepared) {
            return Ok(());
        }
        let is_printing = job.state == PrintState::Printing;
        self.wait_for("the print picture", WAIT_LIMIT, |session| {
            session.window.global::<Printer>().get_has_print_picture()
                && (is_printing || session.picture_arrived.elapsed() >= QUIET_TIME)
        })
    }

    /// Renders the window into `<out>/<number>-<name>.png` and prints the path.
    pub fn capture(&mut self, name: &str) -> Result<(), String> {
        self.pump(SETTLE_TIME);
        self.await_print_picture()?;
        // The clock of the status bar stands still, so that two runs of a scene can be compared pixel by pixel.
        self.window.global::<Printer>().set_clock(FROZEN_CLOCK.into());
        let buffer = self.render();
        let bytes: Vec<u8> = buffer.iter().flat_map(|pixel| [pixel.r, pixel.g, pixel.b]).collect();
        self.count += 1;
        let path = self.options.out.join(format!("{:02}-{name}.png", self.count));
        image::RgbImage::from_raw(self.options.width, self.options.height, bytes)
            .ok_or("buffer size mismatch")?
            .save(&path)
            .map_err(|error| format!("cannot write {}: {error}", path.display()))?;
        println!("{}", path.display());
        Ok(())
    }

    /// Opens a dialog with a tap, captures it as `name` and closes it with a tap on its ✕. Fixed positions of the
    /// reference layout. A dialog dims the page, so it changes much of the picture; after the close only live values
    /// (temperatures, chart) may differ from the picture before.
    pub fn capture_dialog_by_taps(&mut self, open: (f32, f32), name: &str, close: (f32, f32)) -> Result<(), String> {
        let before = self.render();
        self.tap(open.0, open.1);
        self.pump(SETTLE_TIME);
        let opened = self.share_changed(&before);
        if opened < DIALOG_CHANGED_SHARE {
            return Err(format!("a tap at {open:?} does not open the dialog of {name}"));
        }
        self.capture(name)?;
        self.tap(close.0, close.1);
        self.pump(SETTLE_TIME);
        if self.share_changed(&before) > LIVE_CHANGED_SHARE {
            return Err(format!("a tap at {close:?} does not close the dialog of {name}"));
        }
        Ok(())
    }

    /// The share of pixels of the current picture that differ from `before`.
    fn share_changed(&mut self, before: &[Rgb8Pixel]) -> f32 {
        let now = self.render();
        now.iter().zip(before).filter(|(a, b)| a != b).count() as f32 / before.len() as f32
    }

    /// Draws a frame as the event loop would. Only then does Slint create the elements a change brought (a page that
    /// opens and loads its data on `init`).
    pub fn render(&mut self) -> Vec<Rgb8Pixel> {
        let (width, height) = (self.options.width as usize, self.options.height as usize);
        let mut buffer = vec![Rgb8Pixel::default(); width * height];
        self.platform_window.request_redraw();
        self.platform_window.draw_if_needed(|renderer| {
            renderer.render(&mut buffer, width);
        });
        buffer
    }

    /// Puts a finger down at the position (logical pixels of the window).
    pub fn press(&mut self, x: f32, y: f32) {
        self.window.window().dispatch_event(WindowEvent::PointerPressed {
            position: LogicalPosition::new(x, y),
            button: PointerEventButton::Left,
        });
    }

    /// Moves the finger that is down to the position.
    pub fn pointer_move(&mut self, x: f32, y: f32) {
        self.window.window().dispatch_event(WindowEvent::PointerMoved { position: LogicalPosition::new(x, y) });
    }

    /// Lifts the finger again at the position.
    pub fn release(&mut self, x: f32, y: f32) {
        self.window.window().dispatch_event(WindowEvent::PointerReleased {
            position: LogicalPosition::new(x, y),
            button: PointerEventButton::Left,
        });
    }

    /// A short touch at the position.
    pub fn tap(&mut self, x: f32, y: f32) {
        self.press(x, y);
        self.pump(Duration::from_millis(60));
        self.release(x, y);
        self.pump(Duration::from_millis(60));
    }

    /// The jump of the standing fault in the message list, as a tap on its row leads there. The row's position is not
    /// fixed, so the jump goes through the place and name the row carries; it must be `expected`.
    pub fn jump_to_standing_fault(&mut self, expected: Place) -> Result<(), String> {
        let navigation = self.window.global::<Navigation>();
        let message = self.window.global::<Printer>().get_messages().iter().find(|message| message.standing);
        let Some(message) = message else { return Err("no standing fault in the message list".into()) };
        if message.place != expected {
            return Err(format!("the standing fault leads to {:?}, expected {expected:?}", message.place));
        }
        navigation.invoke_go(message.place, message.place_name);
        Ok(())
    }

    /// Presses and releases a key of the physical keyboard (`text` is the character or a `slint::platform::Key`).
    pub fn key(&mut self, text: impl Into<slint::SharedString>) {
        let text = text.into();
        self.window.window().dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        self.window.window().dispatch_event(WindowEvent::KeyReleased { text });
        self.pump(Duration::from_millis(30));
    }

    /// The layout is the 800x480 one that fixed tap positions refer to: the window has exactly that logical size, at
    /// 800x480 itself or fitted from a display of the same shape. Other shapes leave more room on one axis, and what
    /// is aligned to the right or the bottom moves.
    pub fn has_reference_layout(&self) -> bool {
        let window = self.window.window();
        let logical = window.size().to_logical(window.scale_factor());
        (logical.width - DESIGN_WIDTH).abs() < 1.0 && (logical.height - DESIGN_HEIGHT).abs() < 1.0
    }

    /// The Setup tab of Routines at `helper/step/target` (parts may be empty; empty is the list), as a jump from a
    /// message leads there.
    pub fn open_setup(&mut self, name: &str) {
        self.window.global::<Navigation>().set_routines_tab(RoutinesTab::Setup);
        self.window.global::<Navigation>().set_page(Page::Routines);
        self.window.global::<Actions>().invoke_open_setup(name.into());
        self.pump(Duration::from_millis(300));
    }

    pub fn show_page(&mut self, page: Page, name: &str) -> Result<(), String> {
        self.window.global::<Navigation>().set_page(page);
        self.capture(name)
    }
}

/// The fake is the printer in use, saved beside one that never answers (TEST-NET-1, RFC 5737).
fn snapshot_settings(endpoint: &Endpoint) -> Settings {
    let mut settings = Settings::default();
    let unreachable = Endpoint::parse("http://192.0.2.48:7125").expect("a valid address");
    settings.choose_printer(&unreachable, "ender", None);
    settings.choose_printer(endpoint, "voron", None);
    settings
}
