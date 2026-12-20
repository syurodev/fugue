//! The desktop-preferences store: a GPUI model over `PreferencesState` that sends the user's choice of theme to
//! the link and folds the answers back in. Nothing is read until a view asks (`load`), so a locked app reads
//! nothing it has not been asked for; after that the link coming back reads again.

use fugue_hostlink::{Command, Handle, PreferencesCommand, PreferencesUpdate, ThemeMode};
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
    /// A view asked to read once; from then on the link coming back reads again.
    wanted: bool,
}

impl EventEmitter<PreferencesEvent> for PreferencesStore {}

impl PreferencesStore {
    pub fn new(host: Option<Handle>) -> Self {
        Self { state: PreferencesState::default(), host, wanted: false }
    }

    pub fn state(&self) -> &PreferencesState {
        &self.state
    }

    fn send(&self, command: PreferencesCommand) -> bool {
        self.host.as_ref().is_some_and(|host| host.send(Command::Preferences(command)))
    }

    /// Reads the preferences. A view calls it when the settings open and for Retry.
    pub fn load(&mut self, cx: &mut Context<Self>) {
        self.wanted = true;
        self.send(PreferencesCommand::Load);
        cx.notify();
    }

    /// Stores the theme. Returns false when nothing was sent: the document is read-only, a read failed, a write
    /// is running, or the choice is the stored one.
    pub fn set_theme(&mut self, mode: ThemeMode, cx: &mut Context<Self>) -> bool {
        let Some(base) = self.state.begin_save(mode) else {
            return false;
        };
        let command_id = uuid::Uuid::new_v4().to_string();
        let sent = self.send(PreferencesCommand::SetTheme { command_id, base, mode });
        if !sent {
            self.state.fail_to_send();
        }
        cx.notify();
        sent
    }

    pub fn clear_failure(&mut self, cx: &mut Context<Self>) {
        self.state.clear_failure();
        cx.notify();
    }

    /// The link is Connected again: the host may have restarted, so a document already read is read again. A write in
    /// flight is not cleared: every call the link makes ends within its 30 s bound, with an answer or an
    /// `unavailable` one, and that answer frees the write.
    pub fn reconnected(&mut self, cx: &mut Context<Self>) {
        if self.wanted {
            self.load(cx);
        }
    }

    pub fn apply(&mut self, update: PreferencesUpdate, cx: &mut Context<Self>) {
        match update {
            PreferencesUpdate::Loaded { seq, result } => {
                self.state.apply_loaded(seq, result);
            }
            PreferencesUpdate::Saved { result } => {
                let conflict = PreferencesState::is_conflict(&result);
                let ok = self.state.finish_save(result);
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
