//! In-app updates. The updater runs here, in Rust: the webview gets no updater or
//! process permission, only Flowmap's commands, which say what is on offer, install it, and report the
//! download's progress. The updater checks the latest published GitHub release's `latest.json` and
//! verifies the download against the public key in `tauri.conf.json` (`plugins.updater`) before it
//! installs anything.

use serde::Serialize;

/// The setting that turns the automatic checks off (`"off"`); they are on by default.
pub(crate) const CHECK_SETTING: &str = "update_check";

/// This copy of Flowmap, and whether it looks for updates by itself.
#[derive(Serialize, ts_rs::TS)]
pub(crate) struct UpdateSettings {
    /// The running version, from the bundle.
    pub(crate) version: String,
    /// Look for a newer release shortly after launch and every few hours.
    pub(crate) auto_check: bool,
}

/// A newer release, ready to download and install.
#[derive(Serialize, ts_rs::TS)]
pub(crate) struct UpdateOffer {
    pub(crate) version: String,
    /// The running version.
    pub(crate) current: String,
    /// What's new: the release's section of CHANGELOG.md.
    pub(crate) notes: Option<String>,
}

/// How far the download has got, sent as it arrives.
#[derive(Clone, Serialize, ts_rs::TS)]
pub(crate) struct UpdateProgress {
    /// 0 to 100, or nothing while the server has not said how big the download is.
    pub(crate) percent: Option<u8>,
}

impl UpdateProgress {
    /// `received` bytes of `total`, if the server gave a size; never past 100.
    pub(crate) fn of(received: u64, total: Option<u64>) -> Self {
        let percent = total.filter(|&t| t > 0).map(|t| u8::try_from(received.saturating_mul(100) / t).unwrap_or(100).min(100));
        Self { percent }
    }
}

/// Whether the update Rust holds now is the one the webview offered and was accepted: a check that
/// answered since may have replaced it, or found none.
pub(crate) fn still_on_offer(held: Option<&str>, accepted: &str) -> Result<(), String> {
    match held {
        Some(v) if v == accepted => Ok(()),
        Some(v) => Err(format!("Flowmap {v} is on offer now, not {accepted}: check again")),
        None => Err(format!("Flowmap {accepted} is no longer on offer: check again")),
    }
}

/// Whether a stored setting leaves the automatic checks on.
pub(crate) fn checks_by_itself(setting: Option<&str>) -> bool {
    setting != Some("off")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_is_a_whole_percent_and_stops_at_a_hundred() {
        assert_eq!(UpdateProgress::of(0, Some(200)).percent, Some(0));
        assert_eq!(UpdateProgress::of(101, Some(200)).percent, Some(50));
        assert_eq!(UpdateProgress::of(200, Some(200)).percent, Some(100));
        // A server that sends more than it announced.
        assert_eq!(UpdateProgress::of(500, Some(200)).percent, Some(100));
        assert_eq!(UpdateProgress::of(u64::MAX, Some(1)).percent, Some(100));
    }

    #[test]
    fn progress_without_a_size_is_unknown() {
        assert_eq!(UpdateProgress::of(10, None).percent, None);
        assert_eq!(UpdateProgress::of(10, Some(0)).percent, None);
    }

    #[test]
    fn installs_only_the_version_that_was_accepted() {
        assert_eq!(still_on_offer(Some("0.2.0"), "0.2.0"), Ok(()));
        // A check that answered after Install was pressed found a newer release, or none.
        assert!(still_on_offer(Some("0.3.0"), "0.2.0").unwrap_err().contains("check again"));
        assert!(still_on_offer(None, "0.2.0").unwrap_err().contains("check again"));
    }

    #[test]
    fn automatic_checks_are_on_unless_turned_off() {
        assert!(checks_by_itself(None));
        assert!(checks_by_itself(Some("on")));
        assert!(!checks_by_itself(Some("off")));
    }
}
