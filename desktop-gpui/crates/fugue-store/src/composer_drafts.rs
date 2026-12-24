//! The typed text of a composer on its way to the shared library (FUG-581): reported by the views, restored when a target
//! is shown with nothing kept for it, and dropped once the host accepted it. A continuation of `composer.rs`.

use gpui::{App, Context};

use crate::composer::{ComposerEvent, ComposerStore};
use crate::composer_library::ComposerLibrary;

impl ComposerStore {
    /// A view's input now holds `text` for `key`: the other views of this composer take it, and it is kept.
    pub fn typed(&mut self, key: &str, text: &str, cx: &mut Context<Self>) {
        if self.typed.set(key, text) {
            self.state.typed_over(key, text);
            // Held back text leaves the input empty: the stored copy stays until the host answers.
            let stored = if text.is_empty() { self.state.held_text(key).unwrap_or_default() } else { text };
            ComposerLibrary::global(cx).update(cx, |library, cx| library.set_draft(key, stored, cx));
            cx.emit(ComposerEvent::Typed { key: key.to_owned(), text: text.to_owned() });
        }
    }

    /// What a view of this composer last reported typed for `key`.
    pub fn typed_text(&self, key: &str) -> Option<&str> {
        self.typed.get(key)
    }

    /// The text for a target just shown: what was kept in memory, else the draft kept from an earlier run.
    pub(crate) fn restore_draft(&mut self, restored: Option<String>, cx: &mut Context<Self>) -> Option<String> {
        let text = restored?;
        if !text.is_empty() {
            return Some(text);
        }
        let Some(key) = self.state.key() else { return Some(text) };
        // A stored copy of a send still on the way is not put back: Enter would send it again.
        let Some(stored) = ComposerLibrary::global(cx).read(cx).draft(&key).map(str::to_owned) else { return Some(text) };
        if self.state.sent_text(&key) != Some(stored.trim_end()) {
            return Some(stored);
        }
        self.state.hold_back(&key);
        Some(text)
    }

    /// The host accepted a draft's text, or it moved to the session the draft started.
    pub(crate) fn keep_drafts(&self, clear: Option<&(String, String)>, held: Option<&(String, String)>, cx: &mut Context<Self>) {
        let held = held.filter(|(key, _)| self.typed_text(key).is_none_or(str::is_empty));
        let Some((key, text)) = clear.or(held) else { return };
        ComposerLibrary::global(cx).update(cx, |library, cx| library.draft_sent(key, text, cx));
    }
}

/// Keeps text handed on to a session across a restart. It never replaces what is stored for that session.
pub(crate) fn keep_handed(session_id: &str, text: &str, cx: &mut App) {
    ComposerLibrary::global(cx).update(cx, |library, cx| {
        if library.draft(session_id).is_none() {
            library.set_draft(session_id, text, cx);
        }
    });
}
