//! The releases GitHub lists and which of them is an update for this installation.

use super::UpdateChannel;
use serde::{Deserialize, Serialize};
use std::fmt;

/// `X.Y.Z` of a tag or of this build: releases end in `.0`, pre-releases from main count the commits since
/// (`.github/scripts/version.sh`), so the numbers rise across both channels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct ReleaseVersion {
    major: u32,
    minor: u32,
    patch: u32,
}

impl ReleaseVersion {
    /// From `v0.8.4`, `0.8.4` or a local build's `0.8.4-dev` (the suffix is ignored).
    pub fn parse(text: &str) -> Option<Self> {
        let numbers = text.trim().trim_start_matches('v');
        let numbers = numbers.split_once('-').map_or(numbers, |(numbers, _)| numbers);
        let mut parts = numbers.split('.').map(|part| part.parse::<u32>().ok());
        let version = Self { major: parts.next()??, minor: parts.next()??, patch: parts.next()?? };
        parts.next().is_none().then_some(version)
    }
}

impl fmt::Display for ReleaseVersion {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// One entry of `GET /repos/{owner}/{repo}/releases`, as far as the check needs it.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Release {
    pub tag_name: String,
    #[serde(default)]
    pub prerelease: bool,
    #[serde(default)]
    pub draft: bool,
    pub html_url: String,
    #[serde(default)]
    pub assets: Vec<Asset>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Asset {
    pub name: String,
    pub browser_download_url: String,
}

/// What the hint offers to download.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Package {
    /// The APK itself: the browser downloads it and Android offers to install it.
    Apk,
    /// The release page, where the user picks the package of the system.
    ReleasePage,
}

impl Package {
    pub fn of_this_platform() -> Self {
        if cfg!(target_os = "android") { Self::Apk } else { Self::ReleasePage }
    }
}

/// A newer release than this build, with where to get it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AvailableUpdate {
    pub version: String,
    pub prerelease: bool,
    pub url: String,
}

/// The newest release of the channel if it is newer than `current`. Beta takes the newest of releases and
/// pre-releases, since a release can follow the last pre-release.
pub fn newest_update(
    releases: &[Release],
    channel: UpdateChannel,
    current: ReleaseVersion,
    package: Package,
) -> Option<AvailableUpdate> {
    let offered = |release: &&Release| match channel {
        UpdateChannel::Stable => !release.draft && !release.prerelease,
        UpdateChannel::Beta => !release.draft,
        UpdateChannel::Off => false,
    };
    let (version, release) = releases
        .iter()
        .filter(offered)
        .filter_map(|release| Some((ReleaseVersion::parse(&release.tag_name)?, release)))
        .max_by_key(|(version, _)| *version)?;
    (version > current).then(|| AvailableUpdate {
        version: version.to_string(),
        prerelease: release.prerelease,
        url: download_url(release, package),
    })
}

/// The APK of the release (only the app Sailhand is attached, not Sailhand Dev); the release page without one.
fn download_url(release: &Release, package: Package) -> String {
    let apk = || release.assets.iter().find(|asset| asset.name.ends_with(".apk"));
    match package {
        Package::Apk => apk().map_or(&release.html_url, |asset| &asset.browser_download_url).clone(),
        Package::ReleasePage => release.html_url.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str, prerelease: bool) -> Release {
        Release {
            tag_name: tag.to_owned(),
            prerelease,
            draft: false,
            html_url: format!("https://github.com/freakydude/sailhand/releases/tag/{tag}"),
            assets: vec![Asset {
                name: format!("sailhand-{}-arm64-v8a-prod-release.apk", tag.trim_start_matches('v')),
                browser_download_url: format!("https://example.invalid/{tag}.apk"),
            }],
        }
    }

    fn version(text: &str) -> ReleaseVersion {
        ReleaseVersion::parse(text).unwrap()
    }

    /// As GitHub lists them (newest first): one pre-release after the last release.
    fn listed() -> Vec<Release> {
        vec![release("v0.8.4", true), release("v0.8.0", false), release("v0.7.0", false)]
    }

    #[test]
    fn versions_read_tags_and_local_builds() {
        assert_eq!(version("v0.8.4").to_string(), "0.8.4");
        assert_eq!(version("0.8.4-dev"), version("0.8.4"));
        assert!(version("0.8.4") < version("0.9.0"));
        assert!(version("0.9.0") < version("0.10.0"));
        assert_eq!(ReleaseVersion::parse("v0.8"), None);
        assert_eq!(ReleaseVersion::parse("v0.8.4.1"), None);
        assert_eq!(ReleaseVersion::parse("latest"), None);
    }

    #[test]
    fn stable_skips_pre_releases() {
        let update = newest_update(&listed(), UpdateChannel::Stable, version("0.7.0"), Package::ReleasePage);

        assert_eq!(update.map(|update| update.version), Some("0.8.0".to_owned()));
        assert_eq!(newest_update(&listed(), UpdateChannel::Stable, version("0.8.0"), Package::ReleasePage), None);
    }

    #[test]
    fn beta_takes_the_newest_of_both() {
        let update = newest_update(&listed(), UpdateChannel::Beta, version("0.8.0"), Package::ReleasePage).unwrap();
        assert_eq!((update.version.as_str(), update.prerelease), ("0.8.4", true));

        let mut released = listed();
        released.insert(0, release("v0.9.0", false));
        let update = newest_update(&released, UpdateChannel::Beta, version("0.8.4"), Package::ReleasePage).unwrap();
        assert_eq!((update.version.as_str(), update.prerelease), ("0.9.0", false));
    }

    #[test]
    fn nothing_when_off_current_or_ahead() {
        assert_eq!(newest_update(&listed(), UpdateChannel::Off, version("0.1.0"), Package::ReleasePage), None);
        assert_eq!(newest_update(&listed(), UpdateChannel::Beta, version("0.8.4"), Package::ReleasePage), None);
        assert_eq!(newest_update(&listed(), UpdateChannel::Beta, version("0.8.5-dev"), Package::ReleasePage), None);
    }

    #[test]
    fn drafts_and_foreign_tags_are_ignored() {
        let mut releases = listed();
        releases.insert(0, Release { draft: true, ..release("v0.9.0", false) });
        releases.insert(0, release("nightly", true));

        let update = newest_update(&releases, UpdateChannel::Beta, version("0.8.0"), Package::ReleasePage);

        assert_eq!(update.map(|update| update.version), Some("0.8.4".to_owned()));
    }

    #[test]
    fn android_gets_the_apk_and_the_page_without_one() {
        let update = newest_update(&listed(), UpdateChannel::Stable, version("0.7.0"), Package::Apk).unwrap();
        assert_eq!(update.url, "https://example.invalid/v0.8.0.apk");

        let without_apk = vec![Release { assets: Vec::new(), ..release("v0.8.0", false) }];
        let update = newest_update(&without_apk, UpdateChannel::Stable, version("0.7.0"), Package::Apk).unwrap();
        assert_eq!(update.url, "https://github.com/freakydude/sailhand/releases/tag/v0.8.0");
    }

    #[test]
    fn reads_the_list_github_sends() {
        // Shortened answer of `GET https://api.github.com/repos/freakydude/sailhand/releases` (2026-11-30).
        let json = r#"[{"tag_name":"v0.8.4","prerelease":true,"draft":false,"name":"Sailhand v0.8.4 (pre-release)",
            "html_url":"https://github.com/freakydude/sailhand/releases/tag/v0.8.4",
            "assets":[{"name":"sailhand-0.8.4-arm64-v8a-prod-release.apk","size":1,
            "browser_download_url":"https://github.com/freakydude/sailhand/releases/download/v0.8.4/sailhand-0.8.4-arm64-v8a-prod-release.apk"}]}]"#;

        let releases: Vec<Release> = serde_json::from_str(json).unwrap();

        assert_eq!(releases[0].tag_name, "v0.8.4");
        assert!(releases[0].prerelease);
        assert!(releases[0].assets[0].browser_download_url.ends_with(".apk"));
    }
}
