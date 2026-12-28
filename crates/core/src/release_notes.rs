//! Release notes of a `web` or `zip` update from GitHub, shown before it is installed. Moonraker names the version
//! (`remote_version` is the release's `tag_name`, `net_deploy.py` l.283) and the repository (`owner`, `repo_name`).
//!
//! Without a token GitHub answers 60 requests an hour per address: a release is asked for once per session, when its
//! dialog opens, and the answer is kept. A failed request is not kept, the next opening asks again.

use crate::sources::moonraker_server::update_manager::ReleaseRepo;
use serde::Deserialize;
use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const API_ROOT: &str = "https://api.github.com/";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
/// What a bullet of the release text becomes.
const BULLET: &str = "• ";

/// One line of the release text without Markdown markers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteLine {
    pub text: String,
    /// A heading (`#`); the others are body or bullets.
    pub heading: bool,
}

#[derive(Deserialize)]
struct Release {
    body: Option<String>,
}

type Notes = HashMap<(ReleaseRepo, String), Vec<NoteLine>>;

/// The release texts fetched in this session, per repository and version.
#[derive(Clone, Default)]
pub struct ReleaseNotesCache {
    notes: Arc<Mutex<Notes>>,
}

impl ReleaseNotesCache {
    /// The text of the release `version` of `repo`: empty when the release has none or does not exist; an error
    /// when GitHub could not be reached or refused (rate limit).
    pub async fn notes(&self, repo: &ReleaseRepo, version: &str) -> Result<Vec<NoteLine>, String> {
        self.notes_with(repo, version, fetch_body).await
    }

    async fn notes_with<F, Fut>(&self, repo: &ReleaseRepo, version: &str, fetch: F) -> Result<Vec<NoteLine>, String>
    where
        F: FnOnce(String) -> Fut,
        Fut: Future<Output = Result<Option<String>, String>>,
    {
        let key = (repo.clone(), version.to_owned());
        if let Some(known) = self.lock().get(&key) {
            return Ok(known.clone());
        }
        let url = release_url(repo, version)?;
        let lines = plain_lines(&fetch(url).await?.unwrap_or_default());
        self.lock().insert(key, lines.clone());
        Ok(lines)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Notes> {
        // A panic while holding the lock cannot leave half a value in a map of whole entries.
        self.notes.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// `https://api.github.com/repos/<owner>/<repo>/releases/tags/<version>`, each part encoded as a path segment.
fn release_url(repo: &ReleaseRepo, version: &str) -> Result<String, String> {
    let mut url = reqwest::Url::parse(API_ROOT).map_err(|error| error.to_string())?;
    url.path_segments_mut().map_err(|()| "no path in the GitHub address".to_owned())?.extend([
        "repos",
        &repo.owner,
        &repo.name,
        "releases",
        "tags",
        version,
    ]);
    Ok(url.into())
}

/// `None` for a release GitHub does not know (404).
async fn fetch_body(url: String) -> Result<Option<String>, String> {
    let user_agent = format!("sailhand/{}", crate::VERSION);
    // Reading the system's roots touches the file system once.
    let client = tokio::task::spawn_blocking(move || crate::moonraker::public_http_client(&user_agent))
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| error.to_string())?;
    let response = client
        .get(url)
        .header("Accept", "application/vnd.github+json")
        .timeout(REQUEST_TIMEOUT)
        .send()
        .await
        .map_err(|error| error.to_string())?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    let response = response.error_for_status().map_err(|error| error.to_string())?;
    let body = response.bytes().await.map_err(|error| error.to_string())?;
    let release: Release = serde_json::from_slice(&body).map_err(|error| format!("unexpected answer: {error}"))?;
    Ok(release.body)
}

/// Headings, bullets, bold text and code without their markers; empty lines and the fences of code blocks are dropped,
/// anything else stays as written.
pub fn plain_lines(markdown: &str) -> Vec<NoteLine> {
    markdown.lines().filter_map(plain_line).collect()
}

fn plain_line(line: &str) -> Option<NoteLine> {
    let line = line.trim();
    if line.is_empty() || line.starts_with("```") {
        return None;
    }
    let line = without_pairs(&without_pairs(line, "`"), "**");
    if line.starts_with('#') {
        let text = line.trim_start_matches('#').trim();
        return (!text.is_empty()).then(|| NoteLine { text: text.to_owned(), heading: true });
    }
    let text = ["- ", "* ", "+ "]
        .iter()
        .find_map(|marker| line.strip_prefix(marker))
        .map_or_else(|| line.clone(), |item| format!("{BULLET}{}", item.trim_start()));
    Some(NoteLine { text, heading: false })
}

/// `text` without the markers that stand in pairs around a part of it; a single one stays.
fn without_pairs(text: &str, marker: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once(marker)
        && let Some((inside, behind)) = after.split_once(marker)
    {
        plain.push_str(before);
        plain.push_str(inside);
        rest = behind;
    }
    plain + rest
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn repo() -> ReleaseRepo {
        ReleaseRepo { owner: "mainsail-crew".to_owned(), name: "mainsail".to_owned() }
    }

    #[test]
    fn markers_of_headings_and_bullets_go_and_empty_lines_too() {
        let lines = plain_lines("## Changes\r\n\r\n- Fix the thing\n* Add `x`\nPlain text\n###\n");

        let shown: Vec<(&str, bool)> = lines.iter().map(|line| (line.text.as_str(), line.heading)).collect();
        assert_eq!(shown, [("Changes", true), ("• Fix the thing", false), ("• Add x", false), ("Plain text", false)]);
    }

    #[test]
    fn markers_of_bold_text_and_code_go_in_pairs_only() {
        let text = |line| plain_lines(line).first().map(|line| line.text.clone()).unwrap_or_default();
        assert_eq!(text("- **Print page**: tap `Clear` or `**`"), "• Print page: tap Clear or **");
        assert_eq!(text("**Note**"), "Note");
        assert_eq!(text("5 ** 2 and a ` alone"), "5 ** 2 and a ` alone");
        assert!(plain_lines("```bash\n```").is_empty());
    }

    #[test]
    fn the_address_encodes_the_version() {
        assert_eq!(
            release_url(&repo(), "v2.1.0 beta/1").unwrap(),
            "https://api.github.com/repos/mainsail-crew/mainsail/releases/tags/v2.1.0%20beta%2F1"
        );
    }

    #[tokio::test]
    async fn an_answer_is_asked_for_once_and_a_failure_again() {
        let cache = ReleaseNotesCache::default();
        let calls = Arc::new(AtomicUsize::new(0));
        let counted = |reply: Result<Option<String>, String>| {
            let calls = calls.clone();
            move |_url: String| {
                calls.fetch_add(1, Ordering::SeqCst);
                std::future::ready(reply)
            }
        };

        assert!(cache.notes_with(&repo(), "v2", counted(Err("offline".to_owned()))).await.is_err());
        let first = cache.notes_with(&repo(), "v2", counted(Ok(Some("- one".to_owned())))).await.unwrap();
        let second = cache.notes_with(&repo(), "v2", counted(Err("not asked".to_owned()))).await.unwrap();

        assert_eq!(first, second);
        assert_eq!(first[0].text, "• one");
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn an_unknown_release_has_no_text_and_is_kept_like_one() {
        let cache = ReleaseNotesCache::default();

        let lines = cache.notes_with(&repo(), "v9", |_| std::future::ready(Ok(None))).await.unwrap();

        assert!(lines.is_empty());
    }
}
