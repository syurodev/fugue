//! The typed text of a composer on its way to the shared library (FUG-581): reported by the views, restored when a target
//! is shown with nothing kept for it, and dropped once the host accepted it. A continuation of `composer.rs`.

use gpui::Context;

use crate::composer::{ComposerEvent, ComposerStore};
use crate::composer_library::ComposerLibrary;
use crate::composer_model::Handoff;

impl ComposerStore {
    /// A view's input now holds `text` for `key`: the other views of this composer take it, and it is kept.
    pub fn typed(&mut self, key: &str, text: &str, cx: &mut Context<Self>) {
        if self.typed.set(key, text) {
            self.state.typed_over(key, text);
            ComposerLibrary::global(cx).update(cx, |library, cx| library.set_draft(key, text, cx));
            cx.emit(ComposerEvent::Typed { key: key.to_owned(), text: text.to_owned() });
        }
    }

    /// What a view of this composer last reported typed for `key`.
    pub fn typed_text(&self, key: &str) -> Option<&str> {
        self.typed.get(key)
    }

    /// The text for a target just shown: what was kept in memory, else the draft kept from an earlier run.
    pub(crate) fn restore_draft(&self, restored: Option<String>, cx: &mut Context<Self>) -> Option<String> {
        let text = restored?;
        if !text.is_empty() {
            return Some(text);
        }
        let Some(key) = self.state.key() else { return Some(text) };
        Some(ComposerLibrary::global(cx).read(cx).draft(&key).map_or(text, str::to_owned))
    }

    /// An answer let a draft go (the host accepted it), or moved a new session's text to the session it started.
    pub(crate) fn keep_drafts(&self, clear: Option<&(String, String)>, handoff: Option<&Handoff>, cx: &mut Context<Self>) {
        if clear.is_none() && handoff.is_none() {
            return;
        }
        ComposerLibrary::global(cx).update(cx, |library, cx| {
            if let Some((key, text)) = clear {
                library.draft_sent(key, text, cx);
            }
            if let Some(handoff) = handoff {
                library.set_draft(&handoff.session_id, &handoff.text, cx);
            }
        });
    }
}
