//! The composer's writes (FUG-413, FUG-580): submit (send, steer, queue or start, as the host says), stop, cancel the
//! queued line or the prompts the host holds, and the answers that clear the text and the files only once the host
//! accepted. A continuation of `composer_model.rs`; the picks are in `composer_picks.rs`.

use fugue_hostlink::{prompt_fits, start_send_id, ComposerCommand, RpcFailure, StartSpec, Started, Upload};

use crate::composer_model::{Action, ComposerState, Effect, Handoff, Inflight, Op, Retry, Target};
use crate::composer_words::PROMPT_TOO_LONG;
use crate::failure_codes::is_transient;

impl ComposerState {
    // ---- writes ----

    /// Marks a write of the shown target in flight. `None` when one already is.
    fn begin(&mut self, op: Op, text: &str, files: Vec<u64>) -> Option<()> {
        let key = self.key()?;
        if self.inflight.contains_key(&key) || self.stops.contains(&key) {
            return None;
        }
        self.error = None;
        self.banner_error = None;
        self.pending_line = None;
        self.note = None;
        self.inflight.insert(key, Inflight { op, text: text.to_owned(), files, call: None, resends: 0, held_back: false });
        Some(())
    }

    /// The call a transient failure left to repeat, if this submit is that call again: the same op under the same
    /// command id, whatever the host's state says now (the host dedupes by id, and a Send is not a Steer to it). A
    /// start has no text in its identity, so only the target must match; a send or steer must carry the same text and
    /// the same files, because the host's id covers the text only and would keep the first files.
    pub(crate) fn retry_of(&self, key: &str, text: &str) -> Option<(Op, String)> {
        let r = self.retry.as_ref().filter(|r| r.key == key)?;
        let fits = match r.op {
            Op::Start => self.draft.is_some(),
            _ => r.text == text && r.files == self.held_ids(key),
        };
        fits.then(|| (r.op, r.command_id.clone()))
    }

    /// The files and long pastes of a draft, by id.
    pub(crate) fn held_ids(&self, key: &str) -> Vec<u64> {
        self.files.get(key).map_or_else(Vec::new, |t| t.ids())
    }

    /// Something to send: words, a file or a paste.
    fn has_content(&self, text: &str) -> bool {
        !text.trim().is_empty() || !self.attached().is_empty() || !self.pastes().is_empty()
    }

    /// Whether Enter would send this now: the host's state allows it, or it is the repeat of a call that was lost, and
    /// no file is still pending or refused.
    pub fn can_submit(&self, text: &str) -> bool {
        let Some(key) = self.key() else { return false };
        !self.busy()
            && self.has_content(text)
            && self.files_block().is_none()
            && (self.retry_of(&key, &self.composed(&key, text, &self.held_ids(&key))).is_some() || self.action().is_some())
    }

    /// Enter or the Send button. `None` when the composer cannot submit now; the text stays where it is.
    pub fn submit(&mut self, text: &str, fresh: &str) -> Option<ComposerCommand> {
        let key = self.key()?;
        if self.busy() || !self.has_content(text) || self.files_block().is_some() {
            return None;
        }
        // What was typed, and the prompt that goes: the long pastes follow it.
        let ids = self.held_ids(&key);
        let typed = text.trim_end().to_owned();
        let text = self.composed(&key, &typed, &ids);
        let (op, command_id) = match self.retry_of(&key, &text) {
            Some(again) => again,
            None => {
                let op = match self.action()? {
                    Action::Send => Op::Send,
                    Action::Steer => Op::Steer,
                    Action::Queue => Op::Queue,
                    Action::Start => Op::Start,
                };
                (op, fresh.to_owned())
            }
        };
        let uploads: Vec<Upload> = self.files.get(&key).map_or_else(Vec::new, |t| t.uploads());
        if !prompt_fits(&text, !uploads.is_empty()) {
            self.error = Some((key, PROMPT_TOO_LONG.to_owned()));
            return None;
        }
        let command = match (&self.target, op) {
            (Target::Draft(ws), Op::Start) => {
                ComposerCommand::Start { command_id, spec: self.start_spec(ws), text, files: uploads, requester: 0 }
            }
            (Target::Session(id), Op::Steer) => ComposerCommand::Steer { command_id, session_id: id.clone(), text, files: uploads },
            (Target::Session(id), Op::Queue) => ComposerCommand::QueuePrompt { command_id, session_id: id.clone(), text, files: uploads },
            (Target::Session(id), Op::Send) => ComposerCommand::Send { command_id, session_id: id.clone(), text, files: uploads },
            _ => return None,
        };
        self.begin(op, &typed, ids)?;
        Some(command)
    }

    fn start_spec(&self, workspace_id: &str) -> StartSpec {
        let choice = self.draft.as_ref().map(|d| d.choice.clone()).unwrap_or_default();
        StartSpec {
            vendor: choice.vendor,
            workspace_id: workspace_id.to_owned(),
            root_name: choice.root_name,
            model: choice.model,
            effort: choice.effort,
            permission_mode: choice.permission_mode,
        }
    }

    pub(crate) fn session_write(
        &mut self,
        op: Op,
        fresh: &str,
        build: impl FnOnce(String, String) -> ComposerCommand,
    ) -> Option<ComposerCommand> {
        let Target::Session(id) = self.target.clone() else { return None };
        self.begin(op, "", Vec::new())?;
        Some(build(fresh.to_owned(), id))
    }

    /// The banner's Resume: the host resumes the stopped session on its stored handle. `None` unless the session is stopped and the
    /// host says it is resumable, or while any write of this session is in flight, so a second click sends nothing.
    pub fn resume(&mut self, fresh: &str) -> Option<ComposerCommand> {
        if !self.can_resume() {
            return None;
        }
        let command = self.session_write(Op::Resume, fresh, |command_id, session_id| ComposerCommand::Resume { command_id, session_id })?;
        self.hold_call(&self.key()?, &command);
        Some(command)
    }

    /// The banner's Close: stops a detached session. Its transcript stays, so no confirm is asked.
    pub fn close_session(&mut self, fresh: &str) -> Option<ComposerCommand> {
        if !self.can_close() {
            return None;
        }
        self.session_write(Op::Close, fresh, |command_id, session_id| ComposerCommand::Close { command_id, session_id })
    }

    /// Cancel on the queued line.
    pub fn cancel_queued(&mut self, fresh: &str) -> Option<ComposerCommand> {
        if !self.queued() {
            return None;
        }
        self.session_write(Op::CancelQueued, fresh, |command_id, session_id| ComposerCommand::CancelQueued { command_id, session_id })
    }

    /// The cross on one prompt the host holds.
    pub fn cancel_prompt(&mut self, prompt_id: &str, fresh: &str) -> Option<ComposerCommand> {
        if !self.queue().iter().any(|q| q.id == prompt_id) {
            return None;
        }
        let prompt_id = prompt_id.to_owned();
        self.session_write(Op::CancelPrompts, fresh, |command_id, session_id| ComposerCommand::CancelPrompts {
            command_id,
            session_id,
            prompt_id,
        })
    }

    /// Cancel all of the prompts the host holds.
    pub fn cancel_all_prompts(&mut self, fresh: &str) -> Option<ComposerCommand> {
        if self.queue().is_empty() && self.queue_notice().is_none() {
            return None;
        }
        self.session_write(Op::CancelPrompts, fresh, |command_id, session_id| ComposerCommand::CancelPrompts {
            command_id,
            session_id,
            prompt_id: String::new(),
        })
    }

    fn settle_write(&mut self, key: &str, op: Op) -> Option<Inflight> {
        let held = self.inflight.get(key).is_some_and(|f| f.op == op);
        held.then(|| self.inflight.remove(key)).flatten()
    }

    /// A failure to show. A send, steer or start the host answered (not a lost call) is over: its id is not reused.
    fn failed(&mut self, key: &str, op: Op, failure: &RpcFailure) {
        let shown = Some((key.to_owned(), failure.code.clone()));
        if matches!(op, Op::Resume | Op::Close) {
            self.banner_failed(key, &failure.code);
            return;
        }
        self.error = shown;
        if matches!(op, Op::Send | Op::Steer | Op::Queue | Op::Start) && !is_transient(&failure.code) {
            self.retry = self.retry.take().filter(|r| r.key != key);
        }
    }

    /// The call under `key` is done: its text is not kept for the target any more, unless the user typed on.
    fn forget(&mut self, key: &str, text: &str) {
        if self.stash.get(key).is_some_and(|kept| kept.trim_end() == text) {
            self.stash.remove(key);
        }
        self.retry = self.retry.take().filter(|r| r.key != key);
    }

    /// A send, steer, queued prompt, stop, cancel or mode or model switch answered. The text is cleared only when the host accepted.
    pub fn on_written(&mut self, op: Op, session_id: &str, result: Result<(), RpcFailure>) -> Effect {
        if let Some(command) = result.as_ref().err().and_then(|failure| self.resend(session_id, op, failure)) {
            return Effect { resend: Some(command), ..Effect::default() };
        }
        if op == Op::Interrupt {
            return self.on_stopped(session_id, result);
        }
        let mut effect = Effect::default();
        let Some(held) = self.settle_write(session_id, op) else { return effect };
        match result {
            Ok(()) => {
                if matches!(op, Op::Resume | Op::Close) {
                    self.pending_line = None;
                }
                if self.error.as_ref().is_some_and(|(k, _)| k == session_id) {
                    self.error = None;
                }
                if op == Op::Resume {
                    self.resume_accepted(session_id);
                }
                if op == Op::Close {
                    self.drop_files(session_id);
                }
                if matches!(op, Op::Send | Op::Steer | Op::Queue) {
                    self.tray_mut(session_id).sent(&held.files);
                    self.prune_files();
                    self.forget(session_id, &held.text);
                    effect.clear = Some((session_id.to_owned(), held.text));
                }
                // What changed is read at once; the topic's signal would come anyway, a moment later.
                if self.target == Target::Session(session_id.to_owned()) {
                    effect.commands = self.signal();
                }
            }
            Err(failure) => {
                self.failed(session_id, op, &failure);
                if held.held_back {
                    effect.restore = self.give_back(session_id, held.text);
                }
            }
        }
        effect
    }

    /// Returns held back text to the input that shows its session, or keeps it for when it is shown.
    fn give_back(&mut self, session_id: &str, text: String) -> Option<(String, String)> {
        if self.target == Target::Session(session_id.to_owned()) {
            return Some((session_id.to_owned(), text));
        }
        self.stash.entry(session_id.to_owned()).or_insert(text);
        None
    }

    /// A draft's start answered. A started session opens; when its first send failed the text moves to it and the
    /// failure shows there, so one more Enter sends.
    pub fn on_started(&mut self, draft_key: &str, result: Result<Started, RpcFailure>) -> Effect {
        // The new session opens only if the draft is still what the user looks at.
        let shown = self.key().as_deref() == Some(draft_key);
        // A late first send of a draft the user left has no session composer to repeat it: the start goes out again,
        // and the host attaches both its parts to the first ones.
        let late = match &result {
            Err(failure) => Some(failure),
            Ok(Started { sent: Err(failure), .. }) if !shown => Some(failure),
            Ok(_) => None,
        };
        if let Some(command) = late.and_then(|failure| self.resend(draft_key, Op::Start, failure)) {
            return Effect { resend: Some(command), ..Effect::default() };
        }
        let mut effect = Effect::default();
        let Some(held) = self.settle_write(draft_key, Op::Start) else { return effect };
        match result {
            Err(failure) => self.failed(draft_key, Op::Start, &failure),
            Ok(Started { session_id, sent: Ok(()), .. }) => {
                self.tray_mut(draft_key).sent(&held.files);
                self.prune_files();
                self.forget(draft_key, &held.text);
                effect.clear = Some((draft_key.to_owned(), held.text));
                effect.select = shown.then_some(session_id);
            }
            Ok(Started { session_id, command_id, sent: Err(failure) }) => {
                self.error = Some((session_id.clone(), failure.code.clone()));
                // The start is done; what may repeat is its first send, under the id the link gave it. The host may still
                // be doing it: the session's composer then repeats it at once, unless the draft or its files changed.
                let same = shown && failure.code == "deadline_exceeded" && held.files == self.held_ids(draft_key);
                let send_now = held.call.as_ref().filter(|_| same).map(|call| call.first_send(start_send_id(&command_id), &session_id));
                self.retry = is_transient(&failure.code).then(|| Retry {
                    key: session_id.clone(),
                    op: Op::Send,
                    text: self.composed(draft_key, &held.text, &held.files),
                    files: held.files,
                    command_id: start_send_id(&command_id),
                    send_now,
                });
                self.stash.remove(draft_key);
                effect.clear = Some((draft_key.to_owned(), held.text.clone()));
                effect.select = shown.then(|| session_id.clone());
                let files = self.files.remove(draft_key).unwrap_or_default().settled();
                effect.handoff = Some(Handoff { session_id, text: held.text, error: self.error.take(), retry: self.retry.take(), files });
            }
        }
        effect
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

    /// True while a write waits for the host's answer.
    pub fn writing(&self) -> bool {
        // Files still being checked or read answer to this composer too.
        !self.inflight.is_empty() || !self.stops.is_empty() || self.files.values().any(|t| t.pending())
    }

    /// The prompt of the send, steer or queued prompt in flight for `key`.
    pub fn sent_text(&self, key: &str) -> Option<&str> {
        self.inflight.get(key).filter(|w| matches!(w.op, Op::Send | Op::Steer | Op::Queue)).map(|w| w.text.as_str())
    }

    /// Stops showing any target, keeping the writes in flight and their failure: the next `show` starts afresh.
    pub fn detach(&mut self) {
        self.show(Target::None, None, "");
    }

    /// What a session's failed write leaves, with the text typed for it, to give back when it is shown again.
    pub fn take_handoff(&mut self, session_id: &str, text: String) -> Option<Handoff> {
        let error = self.error.take_if(|(key, _)| key == session_id);
        let retry = self.retry.take_if(|r| r.key == session_id);
        let files = self.files.remove(session_id).unwrap_or_default().settled();
        (error.is_some() || retry.is_some() || !files.is_empty()).then(|| Handoff {
            session_id: session_id.to_owned(),
            text,
            error,
            retry,
            files,
        })
    }

    /// Keeps text typed for a session whose composer is gone: it comes back when the session is shown again.
    pub fn keep_text(&mut self, session_id: &str, text: String) {
        if !text.is_empty() {
            self.stash.insert(session_id.to_owned(), text);
        }
    }

    /// Remembers the call a transient failure may repeat: the store calls this with the id it sent.
    pub fn remember(&mut self, command: &ComposerCommand) {
        let (op, command_id, text) = match command {
            ComposerCommand::Send { command_id, text, .. } => (Op::Send, command_id, text),
            ComposerCommand::Steer { command_id, text, .. } => (Op::Steer, command_id, text),
            ComposerCommand::QueuePrompt { command_id, text, .. } => (Op::Queue, command_id, text),
            ComposerCommand::Start { command_id, text, .. } => (Op::Start, command_id, text),
            _ => return,
        };
        if let Some(key) = self.key() {
            let files = self.inflight.get(&key).map_or_else(Vec::new, |f| f.files.clone());
            self.retry = Some(Retry { key: key.clone(), op, text: text.clone(), files, command_id: command_id.clone(), send_now: None });
            self.hold_call(&key, command);
        }
    }

    /// The connection was lost and came back: nothing sent before it will answer, so no write stays in flight. Returns
    /// held back text that goes back to the input.
    pub fn reconnected(&mut self) -> Option<(String, String)> {
        let held: Vec<(String, String)> = self.inflight.drain().filter(|(_, w)| w.held_back).map(|(k, w)| (k, w.text)).collect();
        let mut restore = None;
        for (key, text) in held {
            restore = self.give_back(&key, text).or(restore);
        }
        self.stops.clear();
        self.resuming.clear();
        self.pending_line = None;
        self.pending = 0;
        self.dirty = false;
        self.settling = false;
        self.files.values_mut().for_each(|t| t.reconnected());
        restore
    }
}
