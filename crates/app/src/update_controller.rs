//! Connects Sailhand's own update check with the About section: channel buttons, what the last check found, and the
//! download in the browser. Only where Moonraker's update manager does not update Sailhand.

use crate::format;
use crate::presenter::Presenter;
use crate::settings_controller::SettingsController;
use crate::{AppWindow, UiSettings};
use chrono::{DateTime, Local};
use sailhand_core::app_update::{CheckConfig, UpdateChannel, UpdateCheck, UpdateStatus};
use slint::ComponentHandle;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::sync::watch;

/// Next to the settings file; Sailhand's own, not meant to be edited.
const RECORD_FILE: &str = "update-check.json";

pub struct UpdateController {
    window: slint::Weak<AppWindow>,
    check: UpdateCheck,
    settings: Rc<SettingsController>,
    presenter: Rc<Presenter>,
    /// Where the found update is downloaded.
    download_url: RefCell<Option<String>>,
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
        let record_file = settings.settings_folder()?.join(RECORD_FILE);
        let (check, statuses) = UpdateCheck::start(runtime, CheckConfig::for_this_build(channel, record_file)?);
        let controller =
            Rc::new(Self { window: window.as_weak(), check, settings, presenter, download_url: RefCell::default() });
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
                controller.download();
            }
        });
    }

    fn follow(self: &Rc<Self>, mut statuses: watch::Receiver<UpdateStatus>) {
        let controller = Rc::downgrade(self);
        let followed = slint::spawn_local(async move {
            loop {
                let status = statuses.borrow_and_update().clone();
                let Some(strong) = controller.upgrade() else { break };
                strong.show(&status);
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

    fn show(&self, status: &UpdateStatus) {
        let Some(window) = self.window.upgrade() else { return };
        let ui = window.global::<UiSettings>();
        let update = match status {
            UpdateStatus::Available { update, .. } => Some(update),
            _ => None,
        };
        ui.set_app_update_available(update.is_some());
        ui.set_app_update_version(update.map(|update| update.version.as_str()).unwrap_or_default().into());
        ui.set_app_update_prerelease(update.is_some_and(|update| update.prerelease));
        ui.set_app_update_checking(*status == UpdateStatus::Checking);
        ui.set_app_update_status(status_text(status, Local::now()).into());
        *self.download_url.borrow_mut() = update.map(|update| update.url.clone());
    }

    fn download(&self) {
        let Some(url) = self.download_url.borrow().clone() else { return };
        let failed = |url: &str| format!("Cannot open the browser; the download is at {url}");
        #[cfg(target_os = "android")]
        {
            let (sender, opened) = tokio::sync::oneshot::channel();
            crate::android::open_url::start(url.clone(), move |result| {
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
}
