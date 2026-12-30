//! A write the host is still doing, repeated by itself (FUG-611). A send, steer, queued prompt, start or resume that answers
//! `deadline_exceeded` goes out again as the same call under the same command id, so the host attaches to the first one
//! and no second message exists; the composer stays busy meanwhile and the sentence shows only when the host still has
//! not answered. It goes on after the user leaves the target: only an edit of what was sent stops it, and a lost
//! connection drops the write (`reconnected`). The repeat by hand stays (`retry_of`).

use fugue_hostlink::{composer_refused, Command, ComposerCommand, RpcFailure, StartSpec, Upload};
use gpui::Context;

use crate::composer::{ComposerEvent, ComposerStore};
use crate::composer_drafts::keep_handed;
use crate::composer_model::{ComposerState, Handoff, Inflight, Op};

/// Repeats made without the user. The host answers each within 25 s, so two cover a delivery of over a minute.
const MAX_RESENDS: u8 = 2;

/// A write as it left, so the very same one can leave again.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Call {
    op: Op,
    command_id: String,
    /// The first send's id of a start; empty for the others.
    send_id: String,
    /// Empty for a start.
    session_id: String,
    spec: Option<StartSpec>,
    text: String,
    files: Vec<Upload>,
}

impl std::fmt::Debug for Call {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Call").field("op", &self.op).field("command_id", &self.command_id).finish_non_exhaustive()
    }
}

impl Call {
    fn of(command: &ComposerCommand) -> Option<Self> {
        let mut send = String::new();
        let (op, command_id, session_id, spec, text, files) = match command {
            ComposerCommand::Send { command_id, session_id, text, files } => (Op::Send, command_id, session_id.as_str(), None, text, files),
            ComposerCommand::Steer { command_id, session_id, text, files } => {
                (Op::Steer, command_id, session_id.as_str(), None, text, files)
            }
            ComposerCommand::QueuePrompt { command_id, session_id, text, files } => {
                (Op::Queue, command_id, session_id.as_str(), None, text, files)
            }
            ComposerCommand::Start { command_id, send_id, spec, text, files, .. } => {
                send.clone_from(send_id);
                (Op::Start, command_id, "", Some(spec.clone()), text, files)
            }
            ComposerCommand::Resume { command_id, session_id } | ComposerCommand::Compact { command_id, session_id } => {
                let op = if matches!(command, ComposerCommand::Resume { .. }) { Op::Resume } else { Op::Compact };
                let (command_id, session_id) = (command_id.clone(), session_id.clone());
                let (spec, text, files) = (None, String::new(), Vec::new());
                return Some(Self { op, command_id, send_id: send, session_id, spec, text, files });
            }
            _ => return None,
        };
        let (command_id, session_id) = (command_id.clone(), session_id.to_owned());
        Some(Self { op, command_id, send_id: send, session_id, spec, text: text.clone(), files: files.clone() })
    }

    /// The first send of a start that made `session_id`, under the id the link gave it.
    pub(crate) fn first_send(&self, command_id: String, session_id: &str) -> Self {
        let (session_id, text, files) = (session_id.to_owned(), self.text.clone(), self.files.clone());
        Self { op: Op::Send, command_id, send_id: String::new(), session_id, spec: None, text, files }
    }

    fn command(&self) -> Option<ComposerCommand> {
        let (command_id, session_id) = (self.command_id.clone(), self.session_id.clone());
        let (text, files) = (self.text.clone(), self.files.clone());
        match self.op {
            Op::Send => Some(ComposerCommand::Send { command_id, session_id, text, files }),
            Op::Steer => Some(ComposerCommand::Steer { command_id, session_id, text, files }),
            Op::Queue => Some(ComposerCommand::QueuePrompt { command_id, session_id, text, files }),
            Op::Start => {
                let send_id = self.send_id.clone();
                self.spec.clone().map(|spec| ComposerCommand::Start { command_id, send_id, spec, text, files, requester: 0 })
            }
            Op::Resume => Some(ComposerCommand::Resume { command_id, session_id }),
            Op::Compact => Some(ComposerCommand::Compact { command_id, session_id }),
            _ => None,
        }
    }
}

/// Whether a write of `op` carries what the input holds.
fn of_the_input(op: Op) -> bool {
    !matches!(op, Op::Resume | Op::Compact)
}

impl ComposerState {
    /// Keeps the call of the write in flight under `key`.
    pub(crate) fn hold_call(&mut self, key: &str, command: &ComposerCommand) {
        if let Some(write) = self.inflight.get_mut(key) {
            write.call = Call::of(command);
        }
    }

    /// The command to send again for a write that answered `failure`, leaving it in flight. `None` when it is over.
    pub(crate) fn resend(&mut self, key: &str, op: Op, failure: &RpcFailure) -> Option<ComposerCommand> {
        if failure.code != "deadline_exceeded" {
            return None;
        }
        let held = self.files.get(key).map_or_else(Vec::new, |t| t.ids());
        // A resume and a compaction carry nothing of the input, so what is attached meanwhile is not part of them.
        let same = |w: &&mut Inflight| !of_the_input(op) || w.files == held;
        let write = self.inflight.get_mut(key).filter(|w| w.op == op && w.resends < MAX_RESENDS).filter(same)?;
        let command = write.call.as_ref()?.command()?;
        write.resends += 1;
        Some(command)
    }

    /// The text typed for `key` is now `text`: a write of other words is not repeated any more.
    pub(crate) fn typed_over(&mut self, key: &str, text: &str) {
        // Text held back is not in the input, so typing there edits nothing that was sent.
        if let Some(write) = self.inflight.get_mut(key).filter(|w| of_the_input(w.op) && !w.held_back && w.text != text.trim_end()) {
            write.call = None;
        }
    }

    /// A Stop was pressed: no write of `key` that carries a message goes again by itself. The host forgets one the
    /// Stop cancels, so a repeat would deliver what was stopped. The repeat by hand stays.
    pub(crate) fn stop_repeats(&mut self, key: &str) {
        if let Some(write) = self.inflight.get_mut(key).filter(|w| of_the_input(w.op)) {
            write.call = None;
        }
    }

    /// The text of the write in flight under `key` that is kept out of its input.
    pub(crate) fn held_text(&self, key: &str) -> Option<&str> {
        self.inflight.get(key).filter(|w| w.held_back).map(|w| w.text.as_str())
    }

    /// The input of `key` was left without the text of the write in flight.
    pub(crate) fn hold_back(&mut self, key: &str) {
        if let Some(write) = self.inflight.get_mut(key) {
            write.held_back = true;
        }
    }

    /// The inputs the text was held back from are going away: it is kept like typed text, and the write is a normal one.
    pub(crate) fn unhold(&mut self) {
        let mut held = Vec::new();
        for (key, write) in self.inflight.iter_mut().filter(|(_, w)| w.held_back) {
            write.held_back = false;
            held.push((key.clone(), write.text.clone()));
        }
        for (key, text) in held {
            self.stash_held(&key, text);
        }
    }

    /// Repeats by itself the first send a draft's composer handed on for `session_id`. The call is taken whether it
    /// goes or not, so none is left to go out later.
    pub(crate) fn send_adopted(&mut self, session_id: &str, typed: &str, held_back: bool) -> Option<ComposerCommand> {
        let retry = self.retry.as_mut().filter(|r| r.key == session_id)?;
        let call = retry.send_now.take()?;
        let (op, files) = (retry.op, retry.files.clone());
        if self.inflight.contains_key(session_id) {
            return None;
        }
        let command = call.command()?;
        self.error = None;
        let write = Inflight { op, text: typed.to_owned(), files, call: Some(call), resends: 1, held_back, references: false };
        self.inflight.insert(session_id.to_owned(), write);
        Some(command)
    }
}

impl ComposerStore {
    /// Sends a command as it is. One that cannot leave the app (the link thread is gone) is answered with a lost
    /// connection, so no button stays disabled waiting for an answer.
    pub(crate) fn post(&mut self, command: ComposerCommand, cx: &mut Context<Self>) {
        self.arm_stop(&command, cx);
        let Some(host) = self.host.clone() else {
            self.demo_answer(command, cx);
            return;
        };
        let refusal = composer_refused(&command);
        if !host.send(Command::Composer(command)) {
            for update in refusal {
                self.apply(update, cx);
            }
        }
        cx.notify();
    }

    /// Takes over what a draft's composer hands on (see `ComposerEvent::Handoff`).
    pub fn adopt(&mut self, handoff: Handoff, cx: &mut Context<Self>) {
        let key = handoff.session_id.clone();
        let handed = handoff.text.clone();
        let (text, command) = self.state.adopt(handoff);
        self.arm_expiry(&key, cx);
        keep_handed(&key, &handed, cx);
        if let Some(text) = text {
            cx.emit(ComposerEvent::Restore { key, text });
        }
        if let Some(command) = command {
            self.post(command.stamped(self.requester), cx);
        }
        self.check_files(cx);
        cx.notify();
    }

    /// See `ComposerState::unhold`.
    pub(crate) fn unhold(&mut self) {
        self.state.unhold();
    }
}
