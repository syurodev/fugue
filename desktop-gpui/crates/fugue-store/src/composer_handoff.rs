//! What moves between composers (FUG-580, FUG-611): a draft's hand-off to the session it started, and the text kept
//! for a session whose composer is gone. A continuation of `composer_write.rs`.

use fugue_hostlink::ComposerCommand;

use crate::composer_model::{ComposerState, Handoff, Target};

impl ComposerState {
    /// Returns held back text to the input that shows its session, or keeps it for when it is shown.
    pub(crate) fn give_back(&mut self, session_id: &str, text: String) -> Option<(String, String)> {
        if self.target == Target::Session(session_id.to_owned()) {
            return Some((session_id.to_owned(), text));
        }
        self.stash.entry(session_id.to_owned()).or_insert(text);
        None
    }

    /// Takes over what a draft's composer hands on, or what a dropped pane left behind, and returns the first send to
    /// repeat at once, if any. When this composer shows the session already, its input is live and the stash is not read
    /// again: the text is returned for the view to put in, unless that send is on its way.
    pub fn adopt(&mut self, handoff: Handoff) -> (Option<String>, Option<ComposerCommand>) {
        self.error = handoff.error;
        self.retry = handoff.retry;
        if !handoff.files.is_empty() {
            self.tray_mut(&handoff.session_id).merge(handoff.files);
        }
        let shown = self.target == Target::Session(handoff.session_id.clone());
        let command = self.send_adopted(&handoff.session_id, &handoff.text, shown);
        if shown {
            return (Some(handoff.text).filter(|text| !text.is_empty() && command.is_none()), command);
        }
        self.stash.insert(handoff.session_id, handoff.text);
        (None, command)
    }

    /// What a session's failed write leaves, with the text typed for it, to give back when it is shown again.
    pub fn take_handoff(&mut self, session_id: &str, text: String) -> Option<Handoff> {
        let error = self.error.take_if(|(key, _)| key == session_id);
        let retry = self.retry.take_if(|r| r.key == session_id);
        let files = self.files.remove(session_id).unwrap_or_default().settled();
        let held = self.stash.remove(session_id).filter(|held| *held != text);
        (error.is_some() || retry.is_some() || held.is_some() || !files.is_empty()).then(|| Handoff {
            session_id: session_id.to_owned(),
            text: held.map_or_else(|| text.clone(), |held| joined(&text, held)),
            error,
            retry,
            files,
        })
    }

    /// Keeps text typed for a session whose composer is gone: it comes back when the session is shown again.
    pub fn keep_text(&mut self, session_id: &str, text: String) {
        if !text.is_empty() {
            // A send still on the way may hold text here: what was typed goes above it.
            let sending = self.sent_text(session_id);
            let held = self.stash.get(session_id).filter(|held| Some(held.as_str()) == sending && **held != text);
            let text = held.map(|held| joined(&text, held.clone())).unwrap_or(text);
            self.stash.insert(session_id.to_owned(), text);
        }
    }
}

/// What was typed, then the held back text.
fn joined(typed: &str, held: String) -> String {
    if typed.is_empty() {
        return held;
    }
    format!("{typed}\n{held}")
}
