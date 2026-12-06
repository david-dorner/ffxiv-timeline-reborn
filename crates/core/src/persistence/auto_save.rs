//! Auto-save rules. The UI owns the timers; this module owns the constants
//! and the status the UI exposes.
//!
//! # Working timeline
//!
//! * **Starts only after loading** ([`super::load::load_app_data`] returned), so
//!   the loaded value is never echoed back to disk. Gated by an `enabled`
//!   flag; when it turns off, change tracking stops (see "Teardown").
//! * **Baseline** = the timeline at the moment auto-save is enabled. A change is
//!   any later state in which the timeline is present and differs from the
//!   baseline. In practice: arm the timer
//!   after every store mutation that replaces/edits the timeline, but never for the
//!   initial load itself and never when there is no timeline.
//! * On a change: the baseline is advanced to the new timeline, any pending timer
//!   is cancelled, and a new [`AUTO_SAVE_DEBOUNCE_MS`] timer is armed (trailing
//!   debounce: the save fires 1500 ms after the LAST change). When it fires it
//!   saves the timeline snapshot captured when the timer was armed
//!   ([`super::storage::save_working_timeline`]).
//! * A state with no timeline (`None`) is skipped and does NOT move the baseline.
//! * **Teardown** (`enabled` -> false): stop tracking changes; if a timer was
//!   pending, cancel it and save immediately the CURRENT timeline (if any), so a
//!   quick app-close does not lose the last edit. Nothing is saved when no timer
//!   was pending.
//! * **Status** ([`AutoSaveStatus`]): on a successful save `last_saved_at` = the
//!   completion time as an ISO 8601 UTC timestamp and `error` is cleared; on failure `error`
//!   is set and `last_saved_at` keeps its previous value. No retry.
//!
//! # App-global preferences
//!
//! Job HP defaults, Ability colors, Mit lane layout, Share options and Image export
//! options each auto-save independently of the working timeline and of each other,
//! started after loading (the load via `set_all` / `set_config` is the baseline
//! and is not echoed to disk), and they work with no timeline open.
//! Same debounce ([`PREFERENCE_AUTO_SAVE_DEBOUNCE_MS`] = 1500 ms, trailing), same
//! baseline rule, same teardown flush (flush saves the current value of that
//! preference). Every mutating store call counts as a change, even one that leaves
//! the value identical (the preference object is replaced on every action, e.g.
//! `set_option` with the same value or `reset_job` on an absent job). A save failure
//! is only logged (`"<label> save failed:"`, labels in [`PREFERENCE_LABELS`]); there
//! is no status for preferences.
//!
//! The declined update version is NOT auto-saved: the update flow calls
//! [`super::storage::save_declined_update_version`] explicitly.

use std::io;

use crate::util::now_iso;

/// Debounce for the working-timeline save.
pub const AUTO_SAVE_DEBOUNCE_MS: u64 = 1500;

/// Debounce for every app-global preference save.
pub const PREFERENCE_AUTO_SAVE_DEBOUNCE_MS: u64 = 1500;

/// The labels used when a preference save fails
/// (`"{label} save failed:"`).
pub const PREFERENCE_LABELS: PreferenceLabels = PreferenceLabels {
    job_hp_defaults: "Job HP defaults",
    ability_colors: "Ability colors",
    mit_lane_layout: "Mit lane layout",
    share_options: "Share options",
    app_settings: "App settings",
};

pub struct PreferenceLabels {
    pub job_hp_defaults: &'static str,
    pub ability_colors: &'static str,
    pub mit_lane_layout: &'static str,
    pub share_options: &'static str,
    pub app_settings: &'static str,
}

/// Auto-save status: when the last successful save finished and the last
/// save's error, if it failed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AutoSaveStatus {
    /// ISO 8601 UTC timestamp with milliseconds of the last successful save.
    pub last_saved_at: Option<String>,
    /// Message of the last save's failure; cleared by the next success.
    pub error: Option<String>,
}

impl AutoSaveStatus {
    /// Apply the outcome of one working-timeline save.
    pub fn record_save_result(&mut self, result: &io::Result<()>) {
        match result {
            Ok(()) => {
                self.last_saved_at = Some(now_iso());
                self.error = None;
            }
            Err(e) => self.error = Some(e.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // These pin the status transitions.

    #[test]
    fn debounce_constants_are_1500_ms() {
        assert_eq!(AUTO_SAVE_DEBOUNCE_MS, 1500);
        assert_eq!(PREFERENCE_AUTO_SAVE_DEBOUNCE_MS, 1500);
    }

    #[test]
    fn success_sets_last_saved_at_and_clears_the_error() {
        let mut s = AutoSaveStatus::default();
        s.record_save_result(&Err(io::Error::other("boom")));
        assert_eq!(s.error.as_deref(), Some("boom"));
        assert_eq!(s.last_saved_at, None);
        s.record_save_result(&Ok(()));
        assert_eq!(s.error, None);
        assert_eq!(s.last_saved_at.as_deref().map(str::len), Some(24));
    }

    #[test]
    fn failure_keeps_the_previous_last_saved_at() {
        let mut s = AutoSaveStatus::default();
        s.record_save_result(&Ok(()));
        let saved = s.last_saved_at.clone();
        s.record_save_result(&Err(io::Error::other("disk full")));
        assert_eq!(s.last_saved_at, saved);
        assert_eq!(s.error.as_deref(), Some("disk full"));
    }
}
