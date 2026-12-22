//! Connects Sailhand's own update check with the About section: channel buttons, what the last check found, and the
//! way to the update. The browser fetches it: on Android the APK of the release, which Android's installer opens from
//! the download; elsewhere the release page. Only where Moonraker's update manager does not update Sailhand.
//!
//! Sailhand does not install updates itself: the permission for that (`REQUEST_INSTALL_PACKAGES`) made Google Play
//! Protect block 0.8.5 as harmful; the same APK without it installs.

use crate::format;
use crate::presenter::Presenter;
use crate::settings_controller::SettingsController;
use crate::{AppWindow, UiSettings};
use chrono::{DateTime, Local};
use sailhand_core::app_update::{AvailableUpdate, CheckConfig, UpdateChannel, UpdateCheck, UpdateStatus};
use slint::ComponentHandle;
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::sync::watch;

/// Next to the settings file; Sailhand's own, not meant to be edited.
const RECORD_FILE: &str = "update-check.json";
/// Where 0.8.5 downloaded update packages (Android `files/updates`); removed at start.
const LEFT_PACKAGE_FOLDER: &str = "updates";

pub struct UpdateController {
    window: slint::Weak<AppWindow>,
    check: UpdateCheck,
    settings: Rc<SettingsController>,
    presenter: Rc<Presenter>,
    status: RefCell<UpdateStatus>,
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
        remove_left_packages(&folder.join(LEFT_PACKAGE_FOLDER));
        let config = CheckConfig::for_this_build(channel, folder.join(RECORD_FILE))?;
        let (check, statuses) = UpdateCheck::start(runtime, config);
        let controller = Rc::new(Self {
            window: window.as_weak(),
            check,
            settings,
            presenter,
            status: RefCell::new(UpdateStatus::NotChecked),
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
        ui.set_app_update_available(update.is_some());
        ui.set_app_update_version(update.map(|update| update.version.as_str()).unwrap_or_default().into());
        ui.set_app_update_prerelease(update.is_some_and(|update| update.prerelease));
        ui.set_app_update_checking(*status == UpdateStatus::Checking);
        ui.set_app_update_status(status_text(&status, Local::now()).into());
    }

    fn get_update(&self) {
        let Some(url) = self.update_of(&self.status.borrow()).map(|update| update_link(update).to_owned()) else {
            return;
        };
        let failed = |url: &str| format!("Cannot open the browser; the update is at {url}");
        #[cfg(target_os = "android")]
        {
            let (sender, opened) = tokio::sync::oneshot::channel();
            crate::android::intents::open_url(url.clone(), move |result| {
                let _ = sender.send(result);
            });
            let presenter = Rc::downgrade(&self.presenter);
            let _ = slint::spawn_local(async move {
                if let (Ok(Err(_)), Some(presenter)) = (opened.await, presenter.upgrade()) {
                    presenter.show_display_notice(&failed(&url), true);
                }
            });
        }
        #[cfg(not(target_os = "android"))]
        if let Err(error) = open_in_browser(&url) {
            log::warn!("cannot open {url}: {error}");
            self.presenter.show_display_notice(&failed(&url), true);
        }
    }
}

/// Android: the APK itself, so the browser downloads it at once; elsewhere, or without an APK, the release page.
fn update_link(update: &AvailableUpdate) -> &str {
    update.apk_url.as_deref().filter(|_| cfg!(target_os = "android")).unwrap_or(&update.page_url)
}

fn remove_left_packages(folder: &Path) {
    match std::fs::remove_dir_all(folder) {
        Ok(()) => log::info!("removed the update packages left in {}", folder.display()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => log::warn!("cannot remove {}: {error}", folder.display()),
    }
}

/// The system's handler for web addresses; it returns at once and the browser runs on its own.
#[cfg(not(target_os = "android"))]
fn open_in_browser(url: &str) -> std::io::Result<()> {
    let program = if cfg!(windows) { "explorer" } else { "xdg-open" };
    std::process::Command::new(program).arg(url).spawn().map(drop)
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
    fn android_gets_the_apk_and_others_the_release_page() {
        let mut update = AvailableUpdate {
            version: "0.8.6".to_owned(),
            prerelease: false,
            page_url: "https://github.com/freakydude/sailhand/releases/tag/v0.8.6".to_owned(),
            apk_url: Some("https://github.com/freakydude/sailhand/releases/download/v0.8.6/sailhand.apk".to_owned()),
        };
        let expected =
            if cfg!(target_os = "android") { update.apk_url.clone().unwrap() } else { update.page_url.clone() };
        assert_eq!(update_link(&update), expected);

        update.apk_url = None;
        assert_eq!(update_link(&update), update.page_url);
    }

    #[test]
    fn left_packages_go_and_a_missing_folder_is_fine() {
        let settings = tempfile::tempdir().unwrap();
        let left = settings.path().join(LEFT_PACKAGE_FOLDER);
        std::fs::create_dir(&left).unwrap();
        std::fs::write(left.join("sailhand-0.8.5.apk"), b"apk").unwrap();

        remove_left_packages(&left);
        assert!(!left.exists());
        remove_left_packages(&left);
    }
}
