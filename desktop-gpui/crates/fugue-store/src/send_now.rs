//! "Send now" on a message that waits (FUG-684): the host's words for the control, and the messages a call is out for.
//! One call per item; a refusal is shown by the composer (`composer_stop.rs`).

use std::collections::{HashMap, HashSet};

use fugue_hostlink::pb::transcript::TranscriptRowSpec;
use fugue_hostlink::{Command, ComposerCommand, RpcFailure};
use gpui::Context;

use crate::composer_model::{ComposerState, Effect};
use crate::composer_words::{SEND_NOW_FAILED, SEND_NOW_SAID, SEND_NOW_UNANSWERED};
use crate::rows_model::RowsState;
use crate::transcript::{now_ms, Transcript};

/// The kind of the host's chip on a message that waits to be taken.
pub const WAITING: &str = "waiting";

/// How long after a waiting message is taken its bubble may still fade to the normal one: one drawn later is just drawn.
pub const TAKEN_MS: u64 = 1500;

/// The host's words for the control, from `ComposerSession`; no label while the vendor does not offer it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SendNowWords {
    pub label: String,
    pub tooltip: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct SendNowState {
    words: SendNowWords,
    asking: HashSet<String>,
    /// The messages seen waiting, and when each one that no longer does was taken.
    waiting: HashSet<String>,
    taken: HashMap<String, u64>,
}

impl SendNowState {
    /// Forgets the calls out (a vault lock).
    pub(super) fn clear_inflight(&mut self) {
        self.asking.clear();
    }

    /// An item of the transcript as it now is, at `now_ms`.
    pub(super) fn saw(&mut self, item_id: &str, spec: &TranscriptRowSpec, now_ms: u64) {
        if spec.chips.iter().any(|chip| chip.kind == WAITING) {
            self.taken.remove(item_id);
            self.waiting.insert(item_id.to_owned());
        } else if self.waiting.remove(item_id) && spec.chips.is_empty() {
            // One that was not delivered has a chip that says so: it was not taken.
            self.taken.insert(item_id.to_owned(), now_ms);
        }
    }
}

impl RowsState {
    pub fn send_now(&self) -> &SendNowWords {
        &self.task_controls.send_now.words
    }

    /// Returns true when the words changed.
    pub fn set_send_now(&mut self, words: SendNowWords) -> bool {
        let changed = self.task_controls.send_now.words != words;
        self.task_controls.send_now.words = words;
        changed
    }

    /// Whether the message of `item_id` waited and was taken a moment ago.
    pub fn just_taken(&self, item_id: &str, now_ms: u64) -> bool {
        self.task_controls.send_now.taken.get(item_id).is_some_and(|at| now_ms.saturating_sub(*at) <= TAKEN_MS)
    }

    /// True while the call for this message is out.
    pub fn sending_now(&self, item_id: &str) -> bool {
        self.task_controls.send_now.asking.contains(item_id)
    }

    /// The command of a press, or `None`: no session, a locked vault, not offered, a message that does not wait, or a
    /// call already out for it.
    pub fn request_send_now(&mut self, item_id: &str, command_id: String) -> Option<ComposerCommand> {
        let session_id = self.session()?.to_owned();
        if self.locked() || self.task_controls.send_now.words.label.is_empty() || self.sending_now(item_id) {
            return None;
        }
        if !self.item(item_id)?.spec.chips.iter().any(|chip| chip.kind == WAITING) {
            return None;
        }
        self.task_controls.send_now.asking.insert(item_id.to_owned());
        Some(ComposerCommand::SendNow { command_id, session_id, item_id: item_id.to_owned() })
    }

    /// The host answered for `item_id`. Returns true when a call was out for it.
    pub fn on_sent_now(&mut self, item_id: &str) -> bool {
        self.task_controls.send_now.asking.remove(item_id)
    }
}

impl Transcript {
    /// The host's words for the control, from `ComposerSession`.
    pub fn set_send_now(&mut self, words: SendNowWords, cx: &mut Context<Self>) {
        if self.live.as_mut().is_some_and(|live| live.rows.set_send_now(words)) {
            cx.notify();
        }
    }

    /// The press on "Send now" under the waiting message `item_id`.
    pub fn send_now(&mut self, item_id: &str, cx: &mut Context<Self>) {
        let Some(live) = self.live.as_mut() else { return };
        if let Some(command) = live.rows.request_send_now(item_id, uuid::Uuid::new_v4().to_string()) {
            live.handle.send(Command::Composer(command));
            cx.notify();
        }
    }

    /// Whether the bubble of `item_id` is to fade from the waiting one: it was taken a moment ago and motion is on.
    pub fn taken_fade(&self, item_id: &str, reduced_motion: bool) -> bool {
        !reduced_motion && self.live.as_ref().is_some_and(|live| live.rows.just_taken(item_id, now_ms()))
    }

    pub fn on_sent_now(&mut self, item_id: &str, cx: &mut Context<Self>) {
        if self.live.as_mut().is_some_and(|live| live.rows.on_sent_now(item_id)) {
            cx.notify();
        }
    }
}

impl ComposerState {
    /// A Send now answered. A refusal shows where the composer shows a refused control, with the host's sentence
    /// (`ComposerUpdate::Line`) when it sent one, and otherwise with words that say the message still waits. It is no
    /// write of the composer: nothing in flight is touched, the line of a refused write included.
    pub(crate) fn on_hurried(&mut self, session_id: &str, result: Result<(), RpcFailure>) -> Effect {
        let ours =
            |error: &Option<(String, String)>| error.as_ref().is_some_and(|(key, code)| key == session_id && code.starts_with("send_now."));
        let Err(failure) = result else {
            if ours(&self.error) {
                self.error = None;
                self.said = None;
            }
            return Effect::default();
        };
        let line = self.pending_line.take().filter(|(key, _)| key == session_id);
        let code = match failure.code.as_str() {
            // The session is gone, and the message with it.
            "vendor.session_not_found" => failure.code.as_str(),
            _ if line.is_some() => SEND_NOW_SAID,
            "deadline_exceeded" | "unavailable" | "host.unavailable" => SEND_NOW_UNANSWERED,
            _ => SEND_NOW_FAILED,
        };
        self.said = line;
        self.error = Some((session_id.to_owned(), code.to_owned()));
        Effect::default()
    }
}

#[cfg(test)]
#[path = "send_now_tests.rs"]
mod tests;
