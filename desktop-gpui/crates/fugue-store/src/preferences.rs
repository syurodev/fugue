//! The desktop-preferences store: a GPUI model over `PreferencesState` that sends the user's choice of theme and text
//! size to the link and folds the answers back in. The read starts when the link is Connected (the theme
//! applies at launch) and again each time it comes back; a view can ask for one (`load`).

use fugue_hostlink::{Command, Handle, PreferenceChange, Preferences, PreferencesCommand, PreferencesUpdate, SidebarView, ThemeMode};
use gpui::{Context, EventEmitter};

use crate::preferences_model::PreferencesState;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreferencesEvent {
    /// A write came back. `ok` is false for a refusal, including a conflict.
    Settled { ok: bool },
}

pub struct PreferencesStore {
    state: PreferencesState,
    /// `None` in demo mode and when the link thread did not start: there is nothing to read or write.
    host: Option<Handle>,
}

impl EventEmitter<PreferencesEvent> for PreferencesStore {}

impl PreferencesStore {
    pub fn new(host: Option<Handle>) -> Self {
        Self { state: PreferencesState::default(), host }
    }

    pub fn state(&self) -> &PreferencesState {
        &self.state
    }

    fn send(&self, command: PreferencesCommand) -> bool {
        self.host.as_ref().is_some_and(|host| host.send(Command::Preferences(command)))
    }

    /// Reads the preferences. `connected` calls it when the link comes up; the settings view calls it
    /// when it opens and for Retry.
    pub fn load(&mut self, cx: &mut Context<Self>) {
        self.send(PreferencesCommand::Load);
        cx.notify();
    }

    /// Stores the theme. Returns false when nothing was sent: the document is read-only, a read failed, a write
    /// is running, or the choice is the stored one.
    pub fn set_theme(&mut self, mode: ThemeMode, cx: &mut Context<Self>) -> bool {
        let Some(base) = self.state.begin_save(mode) else {
            return false;
        };
        let sent = self.write(base, PreferenceChange::Theme(mode));
        cx.notify();
        sent
    }

    /// Takes the text size the user chose. It applies at once; the write follows when the document allows one.
    pub fn set_ui_scale(&mut self, scale: f32, cx: &mut Context<Self>) {
        self.state.want_scale(scale);
        self.flush();
        cx.notify();
    }

    /// Takes the sidebar's view the user chose; the write follows when the document allows one.
    pub fn set_sidebar_view(&mut self, view: SidebarView, cx: &mut Context<Self>) {
        self.state.want_view(view);
        self.flush();
        cx.notify();
    }

    /// Writes what was chosen and is not stored yet, one choice at a time.
    fn flush(&mut self) {
        // With no host there is nothing to write: the choice lasts as long as the app.
        if self.host.is_none() {
            return;
        }
        if let Some((base, change)) = self.state.begin_scale_save().or_else(|| self.state.begin_view_save()) {
            self.write(base, change);
        }
    }

    fn write(&mut self, base: Preferences, change: PreferenceChange) -> bool {
        let command_id = uuid::Uuid::new_v4().to_string();
        let sent = self.send(PreferencesCommand::Set { command_id, base, change });
        if !sent {
            self.state.fail_to_send();
        }
        sent
    }

    pub fn clear_failure(&mut self, cx: &mut Context<Self>) {
        self.state.clear_failure();
        cx.notify();
    }

    /// The link is Connected, for the first time or again: the document is read, whether or not a view asked, because
    /// the theme applies at launch. A host that restarted may have changed it, so it is read again each time. A write
    /// in flight is not cleared: every call the link makes ends within its 30 s bound, with an answer or an
    /// `unavailable` one, and that answer frees the write.
    pub fn connected(&mut self, cx: &mut Context<Self>) {
        self.load(cx);
    }

    pub fn apply(&mut self, update: PreferencesUpdate, cx: &mut Context<Self>) {
        match update {
            PreferencesUpdate::Loaded { seq, result } => {
                if self.state.apply_loaded(seq, result) {
                    self.flush();
                }
            }
            PreferencesUpdate::Saved { result } => {
                let conflict = PreferencesState::is_conflict(&result);
                let ok = self.state.finish_save(result);
                if ok {
                    self.flush();
                }
                // The stored document is read back: after a conflict it is the one that won, after a success it
                // confirms what was stored.
                if ok || conflict {
                    self.send(PreferencesCommand::Load);
                }
                cx.emit(PreferencesEvent::Settled { ok });
            }
        }
        cx.notify();
    }
}

#[cfg(test)]
#[path = "preferences_tests.rs"]
mod tests;
