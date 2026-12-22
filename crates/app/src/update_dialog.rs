//! The dialog of an entry in Updates ›: what the update brings, from Moonraker's update status and, for a release,
//! the release text from GitHub (fetched when the dialog opens, kept for the session).

use crate::format;
use crate::items::update_item;
use crate::presenter::Presenter;
use crate::{AppWindow, UpdateChangeItem, UpdateDialog, UpdateNoteItem};
use sailhand_core::release_notes::{NoteLine, ReleaseNotesCache};
use sailhand_core::sources::moonraker_server::update_manager::{
    Commit, ReleaseRepo, UpdateHint, UpdateInfo, UpdateKind,
};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::rc::Rc;

/// Characters of a commit hash shown, as `git log --oneline` does by default.
const SHORT_SHA_LEN: usize = 7;

/// The text of the release `version` of `repo` that the dialog still waits for.
struct ReleaseRequest {
    repo: ReleaseRepo,
    version: String,
}

/// Everything the dialog shows, before the release text arrives.
struct DialogContent {
    title: String,
    versions: String,
    has_update: bool,
    hints: Vec<String>,
    changes: Vec<ChangeRow>,
    more: String,
    link: String,
    packages: Vec<String>,
    release: Option<ReleaseRequest>,
}

struct ChangeRow {
    subject: String,
    detail: String,
    tag: String,
}

fn dialog_content(update: &UpdateInfo) -> DialogContent {
    let item = update_item(update);
    let details = &update.details;
    let not_listed = details.commits_not_listed();
    let release = details
        .release_repo
        .clone()
        .filter(|_| update.has_update() && update.remote_version != "?")
        .map(|repo| ReleaseRequest { repo, version: update.remote_version.clone() });
    DialogContent {
        title: item.label.to_string(),
        versions: item.detail.to_string(),
        has_update: update.has_update(),
        hints: details.hints.iter().map(hint_text).collect(),
        changes: details.listed_commits().into_iter().map(change_row).collect(),
        more: if not_listed > 0 { format!("and {not_listed} more") } else { String::new() },
        link: if details.kind == UpdateKind::Python { details.changelog_url.clone() } else { String::new() },
        packages: details.packages.clone(),
        release,
    }
}

fn hint_text(hint: &UpdateHint) -> String {
    match hint {
        UpdateHint::Dirty => "Modified files".to_owned(),
        UpdateHint::Detached => "Detached HEAD".to_owned(),
        UpdateHint::Corrupt => "Repository is corrupt".to_owned(),
        UpdateHint::Warning(text) | UpdateHint::Anomaly(text) => text.clone(),
    }
}

fn change_row(commit: &Commit) -> ChangeRow {
    let short_sha: String = commit.sha.chars().take(SHORT_SHA_LEN).collect();
    let date = commit.timestamp.map(|seconds| format::unix_date(seconds as f64)).unwrap_or_default();
    let parts = [commit.author.clone(), date, short_sha];
    ChangeRow {
        subject: commit.subject.clone(),
        detail: parts.iter().filter(|part| !part.is_empty()).cloned().collect::<Vec<_>>().join(" · "),
        tag: commit.tag.clone().unwrap_or_default(),
    }
}

pub struct UpdateDialogController {
    window: slint::Weak<AppWindow>,
    runtime: tokio::runtime::Handle,
    presenter: Rc<Presenter>,
    notes: ReleaseNotesCache,
    /// What the dialog shows, or showed last.
    shown: RefCell<Option<UpdateInfo>>,
}

impl UpdateDialogController {
    pub fn bind(window: &AppWindow, runtime: &tokio::runtime::Handle, presenter: Rc<Presenter>) -> Rc<Self> {
        let controller = Rc::new(Self {
            window: window.as_weak(),
            runtime: runtime.clone(),
            presenter,
            notes: ReleaseNotesCache::default(),
            shown: RefCell::default(),
        });
        let weak = Rc::downgrade(&controller);
        controller.presenter.on_updates(move || {
            if let Some(controller) = weak.upgrade() {
                controller.refresh();
            }
        });
        let weak = Rc::downgrade(&controller);
        window.global::<crate::Actions>().on_show_update_details(move |name| {
            if let Some(controller) = weak.upgrade() {
                controller.show(&name);
            }
        });
        controller
    }

    fn show(&self, name: &str) {
        let Some(window) = self.window.upgrade() else { return };
        let Some(update) = self.presenter.update_info(name) else { return };
        self.fill(&window, &update);
        self.shown.replace(Some(update));
        window.global::<UpdateDialog>().set_open(true);
    }

    /// The open dialog follows a new status (after its own update, for one) and closes when its entry is gone.
    fn refresh(&self) {
        let Some(window) = self.window.upgrade() else { return };
        let dialog = window.global::<UpdateDialog>();
        if !dialog.get_open() {
            return;
        }
        match self.presenter.update_info(&dialog.get_name()) {
            None => dialog.set_open(false),
            // An unchanged entry keeps its scroll position and release text.
            Some(update) if self.shown.borrow().as_ref() == Some(&update) => {}
            Some(update) => {
                self.fill(&window, &update);
                self.shown.replace(Some(update));
            }
        }
    }

    fn fill(&self, window: &AppWindow, update: &UpdateInfo) {
        let content = dialog_content(update);
        let dialog = window.global::<UpdateDialog>();
        dialog.set_name(update.name.as_str().into());
        dialog.set_title(content.title.as_str().into());
        dialog.set_versions(content.versions.as_str().into());
        dialog.set_has_update(content.has_update);
        dialog.set_hints(strings_model(&content.hints));
        let changes = content.changes.iter().map(|row| UpdateChangeItem {
            subject: row.subject.as_str().into(),
            detail: row.detail.as_str().into(),
            tag: row.tag.as_str().into(),
        });
        dialog.set_changes(ModelRc::new(VecModel::from(changes.collect::<Vec<_>>())));
        dialog.set_more(content.more.as_str().into());
        dialog.set_link(content.link.as_str().into());
        dialog.set_packages(strings_model(&content.packages));
        dialog.set_notes(ModelRc::new(VecModel::from(Vec::<UpdateNoteItem>::new())));
        dialog.set_notes_loading(content.release.is_some());
        if let Some(request) = content.release {
            self.fetch_notes(request, dialog.get_name(), dialog.get_versions());
        }
    }

    /// Asks GitHub off the event loop; the answer is shown only if the dialog still stands for the same entry
    /// and versions.
    fn fetch_notes(&self, request: ReleaseRequest, entry: SharedString, versions: SharedString) {
        let notes = self.notes.clone();
        let window = self.window.clone();
        self.runtime.spawn(async move {
            let result = notes.notes(&request.repo, &request.version).await;
            if let Err(error) = &result {
                log::info!(
                    "release notes of {}/{} {}: {error}",
                    request.repo.owner,
                    request.repo.name,
                    request.version
                );
            }
            let lines = result.unwrap_or_default();
            let _ = window.upgrade_in_event_loop(move |window| show_notes(&window, &lines, &entry, &versions));
        });
    }
}

fn show_notes(window: &AppWindow, lines: &[NoteLine], entry: &str, versions: &str) {
    let dialog = window.global::<UpdateDialog>();
    if !dialog.get_open() || dialog.get_name() != entry || dialog.get_versions() != versions {
        return;
    }
    let items: Vec<UpdateNoteItem> =
        lines.iter().map(|line| UpdateNoteItem { text: line.text.as_str().into(), heading: line.heading }).collect();
    dialog.set_notes(ModelRc::new(VecModel::from(items)));
    dialog.set_notes_loading(false);
}

fn strings_model(lines: &[String]) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from(lines.iter().map(|line| SharedString::from(line.as_str())).collect::<Vec<_>>()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sailhand_core::sources::moonraker_server::update_manager::parse_update_status;
    use serde_json::json;

    fn entry(name: &str, info: serde_json::Value) -> UpdateInfo {
        parse_update_status(&json!({ "version_info": { name: info } })).remove(0)
    }

    #[test]
    fn a_repository_shows_commits_with_tag_and_the_rest_as_a_count() {
        let update = entry(
            "klipper",
            json!({
                "configured_type": "git_repo", "version": "v1", "remote_version": "v2", "commits_behind_count": 5,
                "is_dirty": true,
                "commits_behind": [
                    { "sha": "0123456789abcdef", "author": "Kevin", "date": "1735000000", "subject": "Fix", "tag": "v2" }
                ]
            }),
        );

        let content = dialog_content(&update);

        assert_eq!(content.versions, "v1 → v2");
        assert_eq!(content.hints, ["Modified files"]);
        assert_eq!(content.more, "and 4 more");
        assert_eq!(content.changes[0].tag, "v2");
        assert!(content.changes[0].detail.starts_with("Kevin · "));
        assert!(content.changes[0].detail.ends_with(" · 0123456"));
        assert!(content.release.is_none());
    }

    #[test]
    fn a_release_with_a_newer_version_asks_for_its_text_and_a_current_one_does_not() {
        let web = |remote: &str| {
            entry(
                "mainsail",
                json!({ "configured_type": "web", "owner": "mainsail-crew", "repo_name": "mainsail",
                        "version": "v2.14.0", "remote_version": remote }),
            )
        };

        let newer = dialog_content(&web("v2.15.0"));
        let current = dialog_content(&web("v2.14.0"));

        assert_eq!(newer.release.map(|request| request.version), Some("v2.15.0".to_owned()));
        assert!(current.release.is_none());
        assert!(!current.has_update);
    }

    #[test]
    fn python_shows_its_changelog_and_the_system_its_packages() {
        let python = entry("tool", json!({ "configured_type": "python", "changelog_url": "https://x.org/c" }));
        let system = entry("system", json!({ "package_count": 1, "package_list": ["libc6"] }));

        assert_eq!(dialog_content(&python).link, "https://x.org/c");
        assert_eq!(dialog_content(&system).packages, ["libc6"]);
    }
}
