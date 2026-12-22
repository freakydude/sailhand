//! Moonraker's `update_manager` component: versions of the installed software and the system packages.

use crate::moonraker::Call;
use serde_json::{Value, json};

/// The entry of the system packages (apt), next to the software repositories.
const SYSTEM: &str = "system";

/// State of a software package in the update manager.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UpdateInfo {
    pub name: String,
    pub version: String,
    pub remote_version: String,
    /// Number of system packages, or 0/1 for software with a newer version.
    pub pending: u32,
    pub valid: bool,
    /// What the update brings and what is odd about the installation, for the dialog of an entry.
    pub details: UpdateDetails,
}

/// Moonraker lists at most this many untagged commits (`git_deploy.py` l.380-387); the rest is only counted.
pub const COMMITS_LISTED: usize = 30;

/// The kind of an updater (`configured_type`: `app_deploy.py` l.321-329, `system_deploy.py` l.146-152; values `web_api` update status).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UpdateKind {
    GitRepo,
    /// `web` and `zip`: releases on GitHub.
    Release,
    Python,
    System,
    #[default]
    Other,
}

/// A commit the repository lacks (`git_deploy.py` `GIT_LOG_FMT` l.196-198, `tag` added l.386).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Commit {
    pub sha: String,
    pub author: String,
    /// Unix time in seconds; Moonraker sends it as text (`%ct`).
    pub timestamp: Option<i64>,
    pub subject: String,
    /// The body after the subject; absent in Moonraker's answer when empty.
    pub message: String,
    pub tag: Option<String>,
}

/// The GitHub repository of a release (`net_deploy.py` `owner`, `repo_name`, l.493-494).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ReleaseRepo {
    pub owner: String,
    pub name: String,
}

/// Something odd about an installation that Moonraker reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateHint {
    /// `is_dirty`: modified files.
    Dirty,
    /// `detached`: HEAD is not on a branch.
    Detached,
    /// `corrupt`: the repository is damaged.
    Corrupt,
    /// One of `warnings`: Moonraker disables updates while there is one (`web_api` `warnings`).
    Warning(String),
    /// One of `anomalies`: updates may proceed.
    Anomaly(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UpdateDetails {
    pub kind: UpdateKind,
    /// The commits behind, at most [`COMMITS_LISTED`] untagged ones plus the tagged ones, newest first.
    pub commits: Vec<Commit>,
    /// All commits behind; more than `commits` when Moonraker cut the list.
    pub commits_behind_count: usize,
    /// Where the release notes of `web`/`zip` come from.
    pub release_repo: Option<ReleaseRepo>,
    pub changelog_url: String,
    /// `system`: the packages with a newer version.
    pub packages: Vec<String>,
    pub hints: Vec<UpdateHint>,
}

impl UpdateDetails {
    /// What to show: the first [`COMMITS_LISTED`] untagged commits and every tagged one, in Moonraker's order.
    pub fn listed_commits(&self) -> Vec<&Commit> {
        let mut untagged = 0;
        let mut listed = Vec::new();
        for commit in &self.commits {
            if commit.tag.is_none() {
                untagged += 1;
                if untagged > COMMITS_LISTED {
                    continue;
                }
            }
            listed.push(commit);
        }
        listed
    }

    /// Commits that are behind but not listed.
    pub fn commits_not_listed(&self) -> usize {
        self.commits_behind_count.saturating_sub(self.listed_commits().len())
    }
}

impl UpdateInfo {
    /// The system packages: `pending` counts packages, there is no version.
    pub fn is_system(&self) -> bool {
        self.name == SYSTEM
    }

    pub fn has_update(&self) -> bool {
        self.pending > 0
    }

    /// Known to be current: nothing pending, a valid repository and a known remote version (Moonraker reports `?`
    /// while it has not looked yet).
    pub fn is_up_to_date(&self) -> bool {
        if self.has_update() || !self.valid {
            return false;
        }
        self.is_system() || (!self.remote_version.is_empty() && self.remote_version != "?")
    }
}

/// `machine.update.status`.
pub fn status_call() -> Call {
    Call::new("machine.update.status")
}

pub fn parse_update_status(result: &Value) -> Vec<UpdateInfo> {
    let Some(version_info) = result.get("version_info").and_then(Value::as_object) else {
        return Vec::new();
    };
    let mut updates: Vec<UpdateInfo> = version_info.iter().map(|(name, info)| update_info(name, info)).collect();
    updates.sort_by(|left, right| (!left.is_system(), &left.name).cmp(&(!right.is_system(), &right.name)));
    updates
}

/// `busy` of `machine.update.status`: an update runs (from any client).
pub fn is_busy(status: &Value) -> bool {
    status.get("busy").and_then(Value::as_bool).unwrap_or_default()
}

/// `notify_update_response` carries the output of a running update; its last message has `complete: true`.
pub fn is_response_complete(response: &Value) -> bool {
    response.get("complete").and_then(Value::as_bool).unwrap_or_default()
}

/// Asks the update manager to look for new versions.
pub fn refresh() -> Call {
    Call::new("machine.update.refresh")
}

pub fn upgrade(name: &str) -> Call {
    Call::with("machine.update.upgrade", json!({ "name": name }))
}

/// Without `name`, Moonraker upgrades every component that has an update (API 1.5.0, `machine.update.upgrade`).
pub fn upgrade_all() -> Call {
    Call::new("machine.update.upgrade")
}

fn update_info(name: &str, info: &Value) -> UpdateInfo {
    let text = |field: &str| info.get(field).and_then(Value::as_str).unwrap_or_default().to_owned();
    if name == SYSTEM {
        let count = info.get("package_count").and_then(Value::as_u64).unwrap_or_default();
        return UpdateInfo {
            name: name.to_owned(),
            version: String::new(),
            remote_version: String::new(),
            pending: u32::try_from(count).unwrap_or(u32::MAX),
            valid: true,
            details: UpdateDetails {
                kind: UpdateKind::System,
                packages: strings(info.get("package_list")),
                ..UpdateDetails::default()
            },
        };
    }
    let version = text("version");
    let remote_version = text("remote_version");
    // A git repository counts the commits it lacks; its version may differ from upstream's because it is ahead
    // (a local commit, another branch). Releases (web clients, zips) have no count, only the two versions.
    let newer = match info.get("commits_behind_count").and_then(Value::as_u64) {
        Some(commits_behind) => commits_behind > 0,
        None => !remote_version.is_empty() && remote_version != "?" && remote_version != version,
    };
    UpdateInfo {
        name: name.to_owned(),
        version,
        remote_version,
        pending: u32::from(newer),
        valid: info.get("is_valid").and_then(Value::as_bool).unwrap_or(true),
        details: update_details(info),
    }
}

fn update_details(info: &Value) -> UpdateDetails {
    let text = |field: &str| info.get(field).and_then(Value::as_str).unwrap_or_default().to_owned();
    let kind = match info.get("configured_type").and_then(Value::as_str) {
        Some("git_repo") => UpdateKind::GitRepo,
        Some("web" | "zip") => UpdateKind::Release,
        Some("python") => UpdateKind::Python,
        _ => UpdateKind::Other,
    };
    let commits: Vec<Commit> = info
        .get("commits_behind")
        .and_then(Value::as_array)
        .map_or_else(Vec::new, |list| list.iter().map(commit).collect());
    let commits_behind_count = info
        .get("commits_behind_count")
        .and_then(Value::as_u64)
        .map_or(commits.len(), |count| usize::try_from(count).unwrap_or(usize::MAX));
    // `owner` and `repo_name` are "?" or missing when Moonraker could not tell (`git_deploy.py` l.252, 357).
    let release_repo = (kind == UpdateKind::Release)
        .then(|| ReleaseRepo { owner: text("owner"), name: text("repo_name") })
        .filter(|repo| is_known(&repo.owner) && is_known(&repo.name));
    UpdateDetails {
        kind,
        commits,
        commits_behind_count,
        release_repo,
        changelog_url: text("changelog_url"),
        packages: Vec::new(),
        hints: hints(info),
    }
}

fn is_known(name: &str) -> bool {
    !name.is_empty() && name != "?"
}

fn commit(entry: &Value) -> Commit {
    let text = |field: &str| entry.get(field).and_then(Value::as_str).unwrap_or_default().to_owned();
    Commit {
        sha: text("sha"),
        author: text("author"),
        timestamp: text("date").parse().ok(),
        subject: text("subject"),
        message: text("message"),
        tag: entry.get("tag").and_then(Value::as_str).filter(|tag| !tag.is_empty()).map(str::to_owned),
    }
}

fn strings(list: Option<&Value>) -> Vec<String> {
    let items = list.and_then(Value::as_array).into_iter().flatten();
    items.filter_map(Value::as_str).map(str::to_owned).collect()
}

/// Moonraker repeats the flags as warnings (`git_deploy.py` l.721-722, 750-760); those texts are left out.
const FLAG_WARNINGS: [&str; 3] = ["Repo is corrupt", "Detached HEAD detected", "Repo is dirty"];

fn hints(info: &Value) -> Vec<UpdateHint> {
    let flag = |field: &str| info.get(field).and_then(Value::as_bool).unwrap_or_default();
    let mut hints = Vec::new();
    for (set, hint) in [
        (flag("corrupt"), UpdateHint::Corrupt),
        (flag("is_dirty"), UpdateHint::Dirty),
        (flag("detached"), UpdateHint::Detached),
    ] {
        if set {
            hints.push(hint);
        }
    }
    let repeated = |line: &str| FLAG_WARNINGS.iter().any(|flag| line.starts_with(flag));
    let warnings = strings(info.get("warnings")).into_iter().filter(|line| !repeated(line));
    hints.extend(warnings.map(UpdateHint::Warning));
    hints.extend(strings(info.get("anomalies")).into_iter().filter(|line| !repeated(line)).map(UpdateHint::Anomaly));
    hints
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_status_lists_system_first_and_detects_new_versions() {
        let updates = parse_update_status(&json!({ "version_info": {
            "klipper": { "version": "v0.12.0-1", "remote_version": "v0.12.0-5", "is_valid": true },
            "moonraker": { "version": "v0.9.3", "remote_version": "v0.9.3" },
            "system": { "package_count": 4, "package_list": ["a", "b", "c", "d"] }
        }}));

        let names: Vec<&str> = updates.iter().map(|update| update.name.as_str()).collect();
        assert_eq!(names, ["system", "klipper", "moonraker"]);
        assert_eq!(updates.iter().map(UpdateInfo::is_system).collect::<Vec<_>>(), [true, false, false]);
        assert_eq!(updates[0].pending, 4);
        assert!(updates[1].has_update());
        assert!(!updates[2].has_update());
    }

    #[test]
    fn a_git_repository_ahead_of_upstream_has_no_update() {
        let updates = parse_update_status(&json!({ "version_info": {
            "klipper": { "version": "v0.12.0-9", "remote_version": "v0.12.0-5", "commits_behind_count": 0 },
            "moonraker": { "version": "v0.9.3-1", "remote_version": "v0.9.3-4", "commits_behind_count": 3 },
            "mainsail": { "version": "v2.12.0", "remote_version": "v2.13.0" }
        }}));

        let pending: Vec<bool> = updates.iter().map(UpdateInfo::has_update).collect();
        assert_eq!(pending, [false, true, true]);
    }

    fn klipper_status() -> Value {
        json!({ "version_info": {
            "klipper": {
                "configured_type": "git_repo", "version": "v0.12.0-1", "remote_version": "v0.12.0-45",
                "commits_behind_count": 45, "is_dirty": true, "detached": false,
                "commits_behind": [
                    { "sha": "aaa", "author": "Kevin", "date": "1644534721", "subject": "stm32: Fix", "message": "Body", "tag": null },
                    { "sha": "bbb", "author": "Kevin", "date": "1644532075", "subject": "Release", "tag": "v0.12.1" }
                ],
                "warnings": ["Repo is dirty.  Detected the following modified files: ['a.py']", "No git repo detected"],
                "anomalies": ["Repo has diverged from remote"]
            }
        }})
    }

    #[test]
    fn a_git_repository_lists_its_commits_with_tags_and_the_rest_as_a_count() {
        let details = &parse_update_status(&klipper_status())[0].details;

        assert_eq!(details.kind, UpdateKind::GitRepo);
        assert_eq!(details.commits.len(), 2);
        assert_eq!(details.commits[0].timestamp, Some(1_644_534_721));
        assert_eq!(details.commits[0].tag, None);
        assert_eq!(details.commits[1].tag.as_deref(), Some("v0.12.1"));
        assert_eq!(details.commits[1].message, "");
        assert_eq!(details.commits_not_listed(), 43);
    }

    #[test]
    fn at_most_thirty_untagged_commits_are_listed_and_every_tagged_one() {
        let mut commits: Vec<Value> = (0..35).map(|n| json!({ "sha": format!("{n}"), "subject": "s" })).collect();
        commits.push(json!({ "sha": "tagged", "subject": "release", "tag": "v1" }));
        let updates = parse_update_status(&json!({ "version_info": { "klipper": {
            "configured_type": "git_repo", "commits_behind": commits, "commits_behind_count": 100
        }}}));
        let details = &updates[0].details;

        assert_eq!(details.listed_commits().len(), COMMITS_LISTED + 1);
        assert_eq!(details.commits_not_listed(), 100 - COMMITS_LISTED - 1);
    }

    #[test]
    fn hints_name_flags_once_and_keep_warnings_and_anomalies() {
        let details = &parse_update_status(&klipper_status())[0].details;

        assert_eq!(
            details.hints,
            [
                UpdateHint::Dirty,
                UpdateHint::Warning("No git repo detected".to_owned()),
                UpdateHint::Anomaly("Repo has diverged from remote".to_owned()),
            ]
        );
    }

    #[test]
    fn releases_know_their_repository_and_the_others_their_extras() {
        let updates = parse_update_status(&json!({ "version_info": {
            "mainsail": { "configured_type": "web", "owner": "mainsail-crew", "repo_name": "mainsail", "version": "v2.1.0", "remote_version": "v2.2.0" },
            "fluidd": { "configured_type": "web", "owner": "?", "repo_name": "?" },
            "tool": { "configured_type": "python", "changelog_url": "https://example.org/changes" },
            "system": { "package_count": 1, "package_list": ["libc6"] }
        }}));

        let by_name = |name: &str| updates.iter().find(|update| update.name == name).unwrap().details.clone();
        assert_eq!(
            by_name("mainsail").release_repo,
            Some(ReleaseRepo { owner: "mainsail-crew".to_owned(), name: "mainsail".to_owned() })
        );
        assert_eq!(by_name("fluidd").release_repo, None);
        assert_eq!(by_name("tool").changelog_url, "https://example.org/changes");
        assert_eq!(by_name("system").packages, ["libc6"]);
    }

    #[test]
    fn up_to_date_only_with_a_known_remote_version_and_a_valid_repository() {
        let updates = parse_update_status(&json!({ "version_info": {
            "klipper": { "version": "v0.12.0-1", "remote_version": "v0.12.0-5" },
            "moonraker": { "version": "v0.9.3", "remote_version": "v0.9.3" },
            "fluidd": { "version": "v1.30.0", "remote_version": "?" },
            "happy_hare": { "version": "v3.0.0", "remote_version": "v3.0.0", "is_valid": false },
            "system": { "package_count": 0 }
        }}));

        let current: Vec<&str> =
            updates.iter().filter(|update| update.is_up_to_date()).map(|update| update.name.as_str()).collect();
        assert_eq!(current, ["system", "moonraker"]);
    }

    #[test]
    fn busy_from_the_status_and_the_end_of_an_update_response() {
        assert!(is_busy(&json!({ "busy": true, "version_info": {} })));
        assert!(!is_busy(&json!({ "version_info": {} })));
        assert!(!is_response_complete(&json!({ "application": "klipper", "message": "Updating", "complete": false })));
        assert!(is_response_complete(&json!({ "application": "klipper", "message": "Done", "complete": true })));
    }
}
