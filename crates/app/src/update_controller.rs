//! Connects Sailhand's own update check with the About section: channel buttons, what the last check found, and the
//! way to the update. Android downloads the APK itself and hands it to its installer; elsewhere the release page
//! opens in the browser. Only where Moonraker's update manager does not update Sailhand.

use crate::format;
use crate::presenter::Presenter;
use crate::settings_controller::SettingsController;
use crate::{AppWindow, UiSettings};
use chrono::{DateTime, Local};
use sailhand_core::app_update::{
    AvailableUpdate, CheckConfig, Download, DownloadState, UpdateChannel, UpdateCheck, UpdateStatus, package_file,
    remove_packages_except,
};
use slint::ComponentHandle;
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::sync::watch;

/// Next to the settings file; Sailhand's own, not meant to be edited.
const RECORD_FILE: &str = "update-check.json";
/// Below the settings folder (on Android `files/`); the FileProvider of the manifest serves this folder.
const PACKAGE_FOLDER: &str = "updates";

pub struct UpdateController {
    window: slint::Weak<AppWindow>,
    runtime: tokio::runtime::Handle,
    check: UpdateCheck,
    settings: Rc<SettingsController>,
    presenter: Rc<Presenter>,
    package_folder: PathBuf,
    status: RefCell<UpdateStatus>,
    download: RefCell<Option<Download>>,
    /// Of the running download; `None` when none runs.
    progress: RefCell<Option<DownloadState>>,
}

impl UpdateController {
    /// Starts the check in the background and binds the About section; `None` if this build cannot take part.
    pub fn start(
        window: &AppWindow,
        runtime: &tokio::runtime::Handle,
        settings: Rc<SettingsController>,
        presenter: Rc<Presenter>,
    ) -> Option<Rc<Self>> {
        let channel = settings.update_channel();
        let folder = settings.settings_folder()?;
        let config = CheckConfig::for_this_build(channel, folder.join(RECORD_FILE))?;
        let (check, statuses) = UpdateCheck::start(runtime, config);
        let controller = Rc::new(Self {
            window: window.as_weak(),
            runtime: runtime.clone(),
            check,
            settings,
            presenter,
            package_folder: folder.join(PACKAGE_FOLDER),
            status: RefCell::new(UpdateStatus::NotChecked),
            download: RefCell::default(),
            progress: RefCell::default(),
        });
        let ui = window.global::<UiSettings>();
        ui.set_app_update_offered(true);
        ui.set_update_channel(channel.as_str().into());
        controller.connect_callbacks(&ui);
        controller.follow(statuses);
        Some(controller)
    }

    fn connect_callbacks(self: &Rc<Self>, ui: &UiSettings<'_>) {
        let controller = Rc::downgrade(self);
        ui.on_update_channel_chosen(move |chosen| {
            let Some(controller) = controller.upgrade() else { return };
            match chosen.parse::<UpdateChannel>() {
                Ok(channel) => {
                    controller.settings.set_update_channel(channel);
                    controller.check.set_channel(channel);
                }
                Err(error) => log::warn!("update channel: {error}"),
            }
        });
        let controller = Rc::downgrade(self);
        ui.on_app_update_check(move || {
            if let Some(controller) = controller.upgrade() {
                controller.check.check_now();
            }
        });
        let controller = Rc::downgrade(self);
        ui.on_app_update_download(move || {
            if let Some(controller) = controller.upgrade() {
                controller.get_update();
            }
        });
        let controller = Rc::downgrade(self);
        ui.on_app_update_cancel(move || {
            if let Some(controller) = controller.upgrade() {
                controller.cancel_download();
            }
        });
    }

    fn follow(self: &Rc<Self>, mut statuses: watch::Receiver<UpdateStatus>) {
        let controller = Rc::downgrade(self);
        let followed = slint::spawn_local(async move {
            loop {
                let status = statuses.borrow_and_update().clone();
                let Some(strong) = controller.upgrade() else { break };
                strong.note_status(status);
                drop(strong);
                if statuses.changed().await.is_err() {
                    break;
                }
            }
        });
        if let Err(error) = followed {
            log::warn!("update check: cannot follow it: {error}");
        }
    }

    fn note_status(&self, status: UpdateStatus) {
        // Packages of installed or replaced releases go; the found one stays for a second try at installing.
        if self.download.borrow().is_none() {
            let keep = self.update_of(&status).map(|update| package_file(&self.package_folder, &update.version));
            remove_packages_except(&self.package_folder, keep.as_deref());
        }
        *self.status.borrow_mut() = status;
        self.show();
    }

    fn update_of<'a>(&self, status: &'a UpdateStatus) -> Option<&'a AvailableUpdate> {
        match status {
            UpdateStatus::Available { update, .. } => Some(update),
            _ => None,
        }
    }

    fn show(&self) {
        let Some(window) = self.window.upgrade() else { return };
        let ui = window.global::<UiSettings>();
        let status = self.status.borrow();
        let update = self.update_of(&status);
        let progress = self.progress.borrow();
        ui.set_app_update_available(update.is_some());
        ui.set_app_update_version(update.map(|update| update.version.as_str()).unwrap_or_default().into());
        ui.set_app_update_prerelease(update.is_some_and(|update| update.prerelease));
        ui.set_app_update_installs(update.and_then(installable_package).is_some());
        ui.set_app_update_checking(*status == UpdateStatus::Checking);
        ui.set_app_update_downloading(progress.is_some());
        ui.set_app_update_progress(progress.as_ref().map_or(-1.0, share));
        let text = progress.as_ref().map_or_else(|| status_text(&status, Local::now()), download_text);
        ui.set_app_update_status(text.into());
    }

    /// Android with an APK: download and install; otherwise the release page in the browser.
    fn get_update(self: &Rc<Self>) {
        let Some(update) = self.update_of(&self.status.borrow()).cloned() else { return };
        match installable_package(&update) {
            Some(url) => self.start_download(url.to_owned(), &update.version),
            None => self.open_page(update.page_url),
        }
    }

    fn start_download(self: &Rc<Self>, url: String, version: &str) {
        if self.download.borrow().is_some() {
            return;
        }
        let download = Download::start(&self.runtime, url, package_file(&self.package_folder, version));
        let mut states = download.states();
        *self.download.borrow_mut() = Some(download);
        let controller = Rc::downgrade(self);
        let followed = slint::spawn_local(async move {
            loop {
                let state = states.borrow_and_update().clone();
                let Some(strong) = controller.upgrade() else { break };
                let running = matches!(state, DownloadState::Running { .. });
                strong.note_download(state);
                drop(strong);
                if !running || states.changed().await.is_err() {
                    break;
                }
            }
        });
        if let Err(error) = followed {
            log::warn!("update download: cannot follow it: {error}");
        }
    }

    fn note_download(&self, state: DownloadState) {
        match state {
            DownloadState::Running { .. } => *self.progress.borrow_mut() = Some(state),
            DownloadState::Done { file } => {
                self.end_download();
                self.install(file);
            }
            DownloadState::Failed { reason } => {
                self.end_download();
                self.presenter.show_notice(&format!("Download failed: {reason}"), true);
            }
        }
        self.show();
    }

    fn cancel_download(&self) {
        if let Some(download) = self.download.borrow().as_ref() {
            download.cancel();
        }
        self.end_download();
        self.show();
    }

    fn end_download(&self) {
        self.download.borrow_mut().take();
        self.progress.borrow_mut().take();
    }

    #[cfg(target_os = "android")]
    fn install(&self, file: PathBuf) {
        let (sender, shown) = tokio::sync::oneshot::channel();
        crate::android::intents::install_package(file, move |result| {
            let _ = sender.send(result);
        });
        let presenter = Rc::downgrade(&self.presenter);
        let _ = slint::spawn_local(async move {
            if let (Ok(Err(error)), Some(presenter)) = (shown.await, presenter.upgrade()) {
                presenter.show_notice(&format!("Cannot start the installer: {error}"), true);
            }
        });
    }

    /// Only Android installs packages itself (see [`installable_package`]).
    #[cfg(not(target_os = "android"))]
    fn install(&self, file: PathBuf) {
        log::warn!("no installer for {}", file.display());
    }

    fn open_page(&self, url: String) {
        let failed = |url: &str| format!("Cannot open the browser; the release is at {url}");
        #[cfg(target_os = "android")]
        {
            let (sender, opened) = tokio::sync::oneshot::channel();
            crate::android::intents::open_url(url.clone(), move |result| {
                let _ = sender.send(result);
            });
            let presenter = Rc::downgrade(&self.presenter);
            let _ = slint::spawn_local(async move {
                if let (Ok(Err(_)), Some(presenter)) = (opened.await, presenter.upgrade()) {
                    presenter.show_notice(&failed(&url), true);
                }
            });
        }
        #[cfg(not(target_os = "android"))]
        if let Err(error) = open_in_browser(&url) {
            log::warn!("cannot open {url}: {error}");
            self.presenter.show_notice(&failed(&url), true);
        }
    }
}

/// The APK to install from within the app: on Android, when the release has one.
fn installable_package(update: &AvailableUpdate) -> Option<&str> {
    update.apk_url.as_deref().filter(|_| cfg!(target_os = "android"))
}

/// The system's handler for web addresses; it returns at once and the browser runs on its own.
#[cfg(not(target_os = "android"))]
fn open_in_browser(url: &str) -> std::io::Result<()> {
    let program = if cfg!(windows) { "explorer" } else { "xdg-open" };
    std::process::Command::new(program).arg(url).spawn().map(drop)
}

/// Share of the download for the bar; negative while the size is unknown.
fn share(state: &DownloadState) -> f32 {
    match state {
        DownloadState::Running { received_bytes, total_bytes: Some(total) } if *total > 0 => {
            (*received_bytes as f64 / *total as f64) as f32
        }
        _ => -1.0,
    }
}

fn download_text(state: &DownloadState) -> String {
    match state {
        DownloadState::Running { received_bytes, total_bytes: Some(total) } => {
            format!("Downloading {}", format::download_progress(*received_bytes, *total))
        }
        DownloadState::Running { received_bytes, total_bytes: None } => {
            format!("Downloading {}", format::data_amount(*received_bytes))
        }
        DownloadState::Done { .. } | DownloadState::Failed { .. } => String::new(),
    }
}

/// The line under the channel: what the last check found and when.
fn status_text(status: &UpdateStatus, now: DateTime<Local>) -> String {
    let moment = |time: &SystemTime| {
        let seconds = time.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs_f64();
        format::unix_moment(now, seconds)
    };
    match status {
        UpdateStatus::Off => String::new(),
        UpdateStatus::NotChecked => "Not checked yet".to_owned(),
        UpdateStatus::Checking => "Checking…".to_owned(),
        UpdateStatus::UpToDate { checked_at } => format!("Up to date, checked at {}", moment(checked_at)),
        UpdateStatus::Available { checked_at, .. } => format!("Checked at {}", moment(checked_at)),
        UpdateStatus::Failed { checked_at } => format!("No answer from GitHub at {}", moment(checked_at)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn the_status_line_says_what_and_when() {
        let now = Local.with_ymd_and_hms(2026, 11, 30, 18, 0, 0).unwrap();
        let today = SystemTime::from(Local.with_ymd_and_hms(2026, 11, 30, 10, 12, 0).unwrap());
        let yesterday = SystemTime::from(Local.with_ymd_and_hms(2026, 11, 29, 9, 5, 0).unwrap());

        assert_eq!(status_text(&UpdateStatus::UpToDate { checked_at: today }, now), "Up to date, checked at 10:12");
        assert_eq!(
            status_text(&UpdateStatus::Failed { checked_at: yesterday }, now),
            "No answer from GitHub at 29.11. 09:05"
        );
        assert_eq!(status_text(&UpdateStatus::NotChecked, now), "Not checked yet");
        assert_eq!(status_text(&UpdateStatus::Off, now), "");
    }

    #[test]
    fn the_download_shows_what_arrived() {
        let known = DownloadState::Running { received_bytes: 7_612_345, total_bytes: Some(18_098_765) };
        let unknown = DownloadState::Running { received_bytes: 512_000, total_bytes: None };

        assert_eq!(download_text(&known), "Downloading 7.6 / 18.1 MB");
        assert!((share(&known) - 0.42).abs() < 0.01);
        assert_eq!(download_text(&unknown), "Downloading 0.5 MB");
        assert!(share(&unknown) < 0.0);
    }
}
