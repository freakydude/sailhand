//! Whether a newer Sailhand is published on GitHub, for installations that Moonraker's update manager does not keep
//! up to date (Android, Windows, a desktop; `install.sh` registers the printer host with Moonraker). Checked in the
//! background at most once a day; a check that fails stays silent apart from the log.

mod checker;
mod download;
mod release;

pub use checker::{CHECK_INTERVAL, CheckConfig, UpdateCheck, UpdateStatus};
pub use download::{Download, DownloadState, package_file, remove_packages_except};
pub use release::{AvailableUpdate, Release, ReleaseVersion, newest_update};

use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

/// Which releases the check offers: only releases, also pre-releases, or none.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UpdateChannel {
    Stable,
    Beta,
    Off,
}

impl UpdateChannel {
    pub const ALL: [Self; 3] = [Self::Stable, Self::Beta, Self::Off];

    /// The channel this build came from ([`crate::BUILD_CHANNEL`]); local and pull request builds check nothing.
    pub fn of_build(build_channel: &str) -> Self {
        match build_channel {
            "stable" => Self::Stable,
            "beta" => Self::Beta,
            _ => Self::Off,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stable => "stable",
            Self::Beta => "beta",
            Self::Off => "off",
        }
    }
}

impl fmt::Display for UpdateChannel {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for UpdateChannel {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let wanted = text.trim().to_ascii_lowercase();
        Self::ALL
            .into_iter()
            .find(|channel| channel.as_str() == wanted)
            .ok_or_else(|| format!("`{}` is not stable, beta or off", text.trim()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_build_channel_decides_the_first_choice() {
        assert_eq!(UpdateChannel::of_build("stable"), UpdateChannel::Stable);
        assert_eq!(UpdateChannel::of_build("beta"), UpdateChannel::Beta);
        assert_eq!(UpdateChannel::of_build("dev"), UpdateChannel::Off);
    }

    #[test]
    fn a_channel_reads_back_what_it_writes() {
        for channel in UpdateChannel::ALL {
            assert_eq!(channel.to_string().parse(), Ok(channel));
        }
        assert_eq!(" Beta ".parse(), Ok(UpdateChannel::Beta));
        assert!("nightly".parse::<UpdateChannel>().is_err());
    }
}
