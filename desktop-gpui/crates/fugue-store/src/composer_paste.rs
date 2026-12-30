//! Long pastes held as chips (FUG-581). The threshold is Electron's (`promptEditorModel.ts`); unlike Electron, which
//! turns the paste into a text file, the text stays part of the prompt: it is appended to what was typed when the prompt
//! is sent, and counts toward the host's prompt limit. A chip lives with the files of its draft key (`attach_model.rs`),
//! so it moves, retries and leaves as they do.

use std::sync::Arc;

use fugue_hostlink::MAX_PROMPT_BYTES;
use gpui::Context;

use crate::attach_model::{next_id, Tray};
use crate::composer::ComposerStore;
use crate::composer_model::{ComposerState, Target};

pub const LONG_PASTE_MIN_CHARS: usize = 2000;
pub const LONG_PASTE_MIN_LINES: usize = 25;
/// The most chips of one draft; a paste past them goes into the field.
pub const MAX_PASTES: usize = 8;

/// One long paste. The words are the user's own: `Debug` shows only the size.
#[derive(Clone)]
pub struct Paste {
    pub id: u64,
    pub text: Arc<str>,
}

impl std::fmt::Debug for Paste {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Paste").field("bytes", &self.text.len()).finish_non_exhaustive()
    }
}

impl Paste {
    pub fn lines(&self) -> usize {
        self.text.split('\n').count()
    }
}

/// Whether a paste becomes a chip instead of filling the field. Characters are counted as Electron counts them.
pub fn is_long_paste(text: &str) -> bool {
    text.split('\n').count() >= LONG_PASTE_MIN_LINES || text.encode_utf16().count() >= LONG_PASTE_MIN_CHARS
}

/// The prompt that goes: what was typed, then each paste after a blank line.
pub(crate) fn compose<'a>(typed: &str, pastes: impl IntoIterator<Item = &'a Paste>) -> String {
    let parts = std::iter::once(typed.trim_end()).chain(pastes.into_iter().map(|p| p.text.trim_end()));
    parts.filter(|part| !part.is_empty()).collect::<Vec<_>>().join("\n\n")
}

impl Tray {
    /// True when the paste was taken as a chip.
    pub(crate) fn add_paste(&mut self, text: &str) -> bool {
        let text = text.replace("\r\n", "\n");
        // One that could never be sent is left to the field, where it can be cut down.
        if !is_long_paste(&text) || text.trim().is_empty() || text.len() > MAX_PROMPT_BYTES || self.pastes().len() >= MAX_PASTES {
            return false;
        }
        self.push_paste(Paste { id: next_id(), text: text.into() });
        true
    }
}

impl ComposerState {
    /// The long pastes of the shown target.
    pub fn pastes(&self) -> &[Paste] {
        self.tray().map_or(&[], Tray::pastes)
    }

    /// The prompt for `typed` with the chips whose ids are in `ids`, from the draft `key`.
    pub(crate) fn composed(&self, key: &str, typed: &str, ids: &[u64]) -> String {
        self.composed_for(key, typed, ids, self.takes_references())
    }

    /// As `composed`, for a host that takes files by their path or not.
    pub(crate) fn composed_for(&self, key: &str, typed: &str, ids: &[u64], references: bool) -> String {
        let tray = self.files.get(key);
        let pastes = tray.map_or(&[][..], Tray::pastes);
        let text = compose(typed.trim_end(), pastes.iter().filter(|p| ids.contains(&p.id)));
        // The paths come last, after the long pastes too.
        let named = tray.filter(|_| !references).map_or_else(String::new, |t| t.lines(ids));
        if named.is_empty() {
            return text;
        }
        let gap = if text.is_empty() { "" } else { "\n" };
        format!("{text}{gap}{named}")
    }

    /// Whether the host of the shown target takes files by their path. Without it they go as text.
    pub(crate) fn takes_references(&self) -> bool {
        match self.target() {
            Target::None => false,
            Target::Draft(_) => self.draft().is_some_and(|d| d.takes_file_references),
            Target::Session(_) => self.host.as_ref().is_some_and(|h| h.takes_file_references),
        }
    }

    pub(crate) fn add_paste(&mut self, text: &str) -> bool {
        let Some(key) = self.key() else { return false };
        let taken = self.tray_mut(&key).add_paste(text);
        self.prune_files();
        taken
    }
}

impl ComposerStore {
    /// A paste of text into the field: true when it became a chip.
    pub fn paste_long(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        let taken = self.state.add_paste(text);
        if taken {
            cx.notify();
        }
        taken
    }
}

#[cfg(test)]
#[path = "composer_paste_tests.rs"]
mod tests;
