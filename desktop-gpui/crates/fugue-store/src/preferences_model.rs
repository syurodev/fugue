//! The desktop-preferences state and its transitions, ported from `desktop/src/renderer/modules/settings/
//! PreferencesCard.tsx` and `data/preferencesModel.ts`. It holds no GPUI and makes no call, so each rule is a
//! plain test. The client shows what the host stored and never guesses: a document it cannot be sure of is
//! read-only, a failed read blocks writes, and a write always names the revision it was made on.

use fugue_hostlink::{PreferenceChange, Preferences, PreferencesGuard as Guard, RpcFailure, SidebarView, ThemeMode, PREFERENCES_CONFLICT};

use crate::settings_errors::preferences_words;

#[derive(Clone, Debug, Default)]
pub struct PreferencesState {
    /// The last document read, or the one just stored.
    pub loaded: Option<Preferences>,
    /// Set while the last read failed. Writes are blocked until a read succeeds.
    pub load_error: Option<String>,
    /// The edit being stored, with the document it was chosen on.
    saving: Option<(Preferences, PreferenceChange)>,
    /// A text size the user chose that the host does not hold yet. It is on screen already: zooming never waits
    /// for a write, and works when the document cannot be written.
    wanted_scale: Option<f32>,
    /// The same for the sidebar's view (FUG-693).
    wanted_view: Option<SidebarView>,
    pub failure: Option<String>,
    load_seq: u64,
}

impl PreferencesState {
    pub fn is_loading(&self) -> bool {
        self.loaded.is_none() && self.load_error.is_none()
    }

    pub fn theme_mode(&self) -> Option<ThemeMode> {
        self.loaded.as_ref().map(|p| p.theme_mode)
    }

    /// The text size to draw: the user's latest choice, else the stored one. `None` while neither is known (unread,
    /// or a document this client cannot trust), which leaves the size on screen alone.
    pub fn ui_scale(&self) -> Option<f32> {
        self.wanted_scale.or_else(|| self.loaded.as_ref().filter(|p| p.guard == Guard::Writable).map(|p| p.ui_scale))
    }

    /// The sidebar's view: the user's latest choice, else the stored one. `None` as for `ui_scale`.
    pub fn sidebar_view(&self) -> Option<SidebarView> {
        self.wanted_view.or_else(|| self.loaded.as_ref().filter(|p| p.guard == Guard::Writable).map(|p| p.sidebar_view))
    }

    /// The stored document is from a newer client: shown as defaults, left unchanged.
    pub fn higher_schema(&self) -> bool {
        self.loaded.as_ref().is_some_and(|p| p.guard == Guard::HigherSchema)
    }

    pub fn is_saving(&self) -> bool {
        self.saving.is_some()
    }

    /// Writes are open only on a document this client may write, read successfully, with no write in flight.
    pub fn can_write(&self) -> bool {
        self.saving.is_none() && self.load_error.is_none() && self.loaded.as_ref().is_some_and(|p| p.guard == Guard::Writable)
    }

    /// An answer to a read. One to an older read than the newest applied is dropped. A failure keeps the last
    /// document on show but blocks writes: its revision may be old.
    pub fn apply_loaded(&mut self, seq: u64, result: Result<Preferences, RpcFailure>) -> bool {
        if seq < self.load_seq {
            return false;
        }
        self.load_seq = seq;
        match result {
            Ok(preferences) => {
                self.loaded = Some(preferences);
                self.load_error = None;
            }
            Err(failure) => self.load_error = Some(words_of_read(&failure.code)),
        }
        true
    }

    /// Claims the write slot for `mode`: the document it was chosen on, to send, or `None` when the write is not
    /// allowed (read-only, failed read, one in flight) or changes nothing.
    pub fn begin_save(&mut self, mode: ThemeMode) -> Option<Preferences> {
        if !self.can_write() || self.theme_mode() == Some(mode) {
            return None;
        }
        self.claim(PreferenceChange::Theme(mode))
    }

    pub fn want_scale(&mut self, scale: f32) {
        self.wanted_scale = Some(scale);
    }

    /// Claims the write slot for the chosen text size, if the host does not hold it and a write is allowed. A choice
    /// made while another write is in flight stays here and is claimed once that write is back.
    pub fn begin_scale_save(&mut self) -> Option<(Preferences, PreferenceChange)> {
        let wanted = self.wanted_scale?;
        if !self.can_write() {
            return None;
        }
        if self.loaded.as_ref().is_some_and(|p| p.ui_scale == wanted) {
            self.wanted_scale = None;
            return None;
        }
        let change = PreferenceChange::UiScale(wanted);
        self.claim(change).map(|base| (base, change))
    }

    pub fn want_view(&mut self, view: SidebarView) {
        self.wanted_view = Some(view);
    }

    /// As `begin_scale_save`, for the sidebar's view.
    pub fn begin_view_save(&mut self) -> Option<(Preferences, PreferenceChange)> {
        let wanted = self.wanted_view?;
        if !self.can_write() {
            return None;
        }
        if self.loaded.as_ref().is_some_and(|p| p.sidebar_view == wanted) {
            self.wanted_view = None;
            return None;
        }
        let change = PreferenceChange::SidebarView(wanted);
        self.claim(change).map(|base| (base, change))
    }

    fn claim(&mut self, change: PreferenceChange) -> Option<Preferences> {
        let base = self.loaded.clone()?;
        self.saving = Some((base.clone(), change));
        // A text size is written in the background: it must not take away what a theme write said.
        if matches!(change, PreferenceChange::Theme(_)) {
            self.failure = None;
        }
        Some(base)
    }

    /// The write could not leave the app: nothing was sent.
    pub fn fail_to_send(&mut self) {
        self.finish_save(Err(RpcFailure { code: "unavailable".into() }));
    }

    /// The answer to the write. On success the document on show is the stored one at its new revision; on a
    /// conflict the sentence says to choose again, and the caller reads the current document. Returns success.
    pub fn finish_save(&mut self, result: Result<u64, RpcFailure>) -> bool {
        let Some((base, change)) = self.saving.take() else {
            return false;
        };
        match result {
            Ok(revision) => {
                self.loaded = base.saved(change, revision).or(Some(base));
                if self.loaded.as_ref().is_some_and(|p| Some(p.ui_scale) == self.wanted_scale) {
                    self.wanted_scale = None;
                }
                if self.loaded.as_ref().is_some_and(|p| Some(p.sidebar_view) == self.wanted_view) {
                    self.wanted_view = None;
                }
                true
            }
            Err(failure) => {
                self.failure = Some(preferences_words(&failure.code));
                false
            }
        }
    }

    pub fn clear_failure(&mut self) {
        self.failure = None;
    }

    /// Whether `result` of a write is the revision conflict, after which the document is read again.
    pub fn is_conflict(result: &Result<u64, RpcFailure>) -> bool {
        matches!(result, Err(failure) if failure.code == PREFERENCES_CONFLICT)
    }
}

fn words_of_read(code: &str) -> String {
    match code {
        "unavailable" | "host.unavailable" => "The host is not reachable. Try again.".into(),
        _ => "Could not read the desktop preferences.".into(),
    }
}

#[cfg(test)]
#[path = "preferences_model_tests.rs"]
mod tests;
