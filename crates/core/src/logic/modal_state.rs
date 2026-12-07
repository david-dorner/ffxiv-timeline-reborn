//! Ephemeral modal state stores. NOT persisted (the update decline persists
//! elsewhere, in declined-update-storage).
//!
//! The seven open/closed modal stores (ability colors, add phase, image export,
//! job defaults, mit lane layout, mit reference, share) are one
//! [`ModalState`] with a field per modal in [`Modals`].
//!
//! The cached evaluation is `state::evaluation::EvaluationCache` and the history
//! record/reset step is the history store's `sync`: neither is re-implemented
//! here.

/// Open/closed flag with `open()` / `close()`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ModalState {
    pub is_open: bool,
}

impl ModalState {
    pub fn open(&mut self) {
        self.is_open = true;
    }

    pub fn close(&mut self) {
        self.is_open = false;
    }
}

/// One [`ModalState`] per modal.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modals {
    pub ability_colors: ModalState,
    pub add_phase: ModalState,
    pub job_defaults: ModalState,
    pub mit_lane_layout: ModalState,
    pub mit_reference: ModalState,
    pub share: ModalState,
}

use super::update_install::DownloadProgress;

/// The pending update surfaced by the startup check (the install action
/// lives with the updater, not here).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingUpdate {
    pub version: String,
    pub body: String,
    /// Where the installer is downloaded from.
    pub download_url: String,
    /// The base64 of the installer's minisign signature file.
    pub signature: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UpdateStatus {
    #[default]
    Idle,
    Downloading,
    Error,
}

/// Whether the update popup may appear: at most once per installed version. `shown_for`
/// is the installed version the popup last appeared for (`None` if never), `running` the
/// version running now. A newer release found later on the same installed version does
/// not pop up again; after an upgrade `running` differs and the popup is due once more.
pub fn update_popup_due(shown_for: Option<&str>, running: &str) -> bool {
    shown_for != Some(running)
}

/// Update Notice state.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UpdateNoticeState {
    pub pending: Option<PendingUpdate>,
    pub is_open: bool,
    pub status: UpdateStatus,
    /// The download so far, while `status` is `Downloading`.
    pub progress: Option<DownloadProgress>,
    /// Why the last install failed, while `status` is `Error`.
    pub error: Option<String>,
}

impl UpdateNoticeState {
    pub fn set_pending(&mut self, pending: PendingUpdate) {
        self.pending = Some(pending);
    }

    /// Once a pending update is found: store it,
    /// and open the Notice only when it is not the version the user already declined
    /// (`declined !== pending.version`) and the popup is still due for the installed
    /// version (`popup_due`, see [`update_popup_due`]). Otherwise only the menu-bar
    /// button shows.
    pub fn found_update(
        &mut self,
        pending: PendingUpdate,
        declined: Option<&str>,
        popup_due: bool,
    ) {
        let open = popup_due && declined != Some(pending.version.as_str());
        self.set_pending(pending);
        if open {
            self.open();
        }
    }

    /// Opening resets the status to `Idle`.
    pub fn open(&mut self) {
        self.is_open = true;
        self.status = UpdateStatus::Idle;
        self.progress = None;
        self.error = None;
    }

    pub fn close(&mut self) {
        self.is_open = false;
    }

    /// Start of an install: `false` (do nothing) with no pending update or an
    /// install already running, else flips to `Downloading` and returns `true`; the
    /// caller then runs the real install and reports back via [`Self::install_finished`].
    pub fn begin_install(&mut self) -> bool {
        if self.pending.is_none() || self.status == UpdateStatus::Downloading {
            return false;
        }
        self.status = UpdateStatus::Downloading;
        self.progress = None;
        self.error = None;
        true
    }

    /// The download has reached `done` bytes (of `total`, when known).
    pub fn set_progress(&mut self, progress: DownloadProgress) {
        if self.status == UpdateStatus::Downloading {
            self.progress = Some(progress);
        }
    }

    /// End of an install that did not start the installer: the Notice stays open with the
    /// reason and the buttons are enabled again. The version is not marked declined.
    pub fn install_failed(&mut self, message: &str) {
        self.status = UpdateStatus::Error;
        self.progress = None;
        self.error = Some(message.to_string());
    }

    /// End of an install that needs no restart (only the dry run reaches it; a real install
    /// quits the app) clears everything.
    pub fn install_succeeded(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modals_start_closed_and_toggle_independently() {
        let mut m = Modals::default();
        assert!(!m.share.is_open && !m.add_phase.is_open);
        m.share.open();
        assert!(m.share.is_open && !m.add_phase.is_open);
        m.share.close();
        assert!(!m.share.is_open);
    }

    fn pending() -> PendingUpdate {
        PendingUpdate {
            version: "1.3.0".into(),
            body: "notes".into(),
            download_url: "https://example.com/setup.exe".into(),
            signature: "c2ln".into(),
        }
    }

    #[test]
    fn install_requires_a_pending_update_and_is_not_reentrant() {
        let mut s = UpdateNoticeState::default();
        assert!(!s.begin_install());
        s.set_pending(pending());
        s.open();
        assert!(s.begin_install());
        assert_eq!(s.status, UpdateStatus::Downloading);
        assert!(!s.begin_install());
    }

    #[test]
    fn install_failure_sets_error_and_reopen_resets_it() {
        let mut s = UpdateNoticeState::default();
        s.set_pending(pending());
        s.open();
        s.begin_install();
        s.install_failed("it broke");
        assert_eq!(s.status, UpdateStatus::Error);
        assert_eq!(s.error.as_deref(), Some("it broke"));
        assert!(s.is_open && s.pending.is_some());
        s.close();
        s.open();
        assert_eq!(s.status, UpdateStatus::Idle);
        assert_eq!(s.error, None);
    }

    #[test]
    fn a_retry_clears_the_previous_failure_and_progress_only_counts_while_downloading() {
        let mut s = UpdateNoticeState::default();
        s.set_pending(pending());
        s.open();
        let half = DownloadProgress {
            done: 5,
            total: Some(10),
        };
        s.set_progress(half);
        assert_eq!(s.progress, None, "not downloading yet");
        assert!(s.begin_install());
        s.set_progress(half);
        assert_eq!(s.progress, Some(half));
        s.install_failed("it broke");
        assert_eq!(s.progress, None);
        assert!(s.begin_install());
        assert_eq!((s.error.as_deref(), s.progress), (None, None));
        s.set_progress(half);
        s.install_failed("again");
        s.set_progress(half);
        assert_eq!(
            s.progress, None,
            "a late report after the failure is ignored"
        );
    }

    #[test]
    fn found_update_opens_the_notice_unless_that_version_was_declined() {
        let mut s = UpdateNoticeState::default();
        s.found_update(pending(), None, true);
        assert!(s.is_open && s.pending.is_some());

        let mut s = UpdateNoticeState::default();
        s.found_update(pending(), Some("1.2.0"), true);
        assert!(s.is_open);

        // Declined this exact version: pending is stored (menu-bar button) but the
        // Notice stays closed.
        let mut s = UpdateNoticeState::default();
        s.found_update(pending(), Some("1.3.0"), true);
        assert!(!s.is_open);
        assert_eq!(s.pending, Some(pending()));
    }

    #[test]
    fn found_update_stays_closed_when_the_popup_was_already_shown() {
        let mut s = UpdateNoticeState::default();
        s.found_update(pending(), None, false);
        assert!(!s.is_open);
        assert_eq!(s.pending, Some(pending()));
    }

    #[test]
    fn the_update_popup_is_due_once_per_installed_version() {
        // First run: never shown.
        assert!(update_popup_due(None, "2.1.1"));
        // Second launch (or a newer release found later) on the same installed version.
        assert!(!update_popup_due(Some("2.1.1"), "2.1.1"));
        // After upgrading, the running version differs from the stored one.
        assert!(update_popup_due(Some("2.1.1"), "2.2.0"));
    }

    #[test]
    fn install_success_clears_everything() {
        let mut s = UpdateNoticeState::default();
        s.set_pending(pending());
        s.open();
        s.begin_install();
        s.install_succeeded();
        assert_eq!(s, UpdateNoticeState::default());
    }
}
