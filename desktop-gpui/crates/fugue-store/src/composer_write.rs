//! The composer's writes and picks (FUG-413, FUG-414): submit (send, steer, queue or start, as the host says), stop, cancel the
//! queued line or the prompts the host holds, switch mode or model, the picks of a draft, and the answers that clear the text only once the host
//! accepted. A continuation of `composer_model.rs`.

use fugue_hostlink::{prompt_fits, start_send_id, Choice, ComposerCommand, RpcFailure, StartSpec, Started, VendorKind};

use crate::composer_model::{Action, ComposerState, Effect, Handoff, Inflight, Op, Retry, Target};
use crate::composer_words::PROMPT_TOO_LONG;
use crate::failure_codes::is_transient;

impl ComposerState {
    // ---- picks in a draft: the host computes the menus for the new choice ----

    fn pick(&mut self, change: impl FnOnce(&mut Choice)) -> Vec<ComposerCommand> {
        let Some(draft) = &self.draft else { return Vec::new() };
        let mut choice = self.picked.clone().unwrap_or_else(|| draft.choice.clone());
        change(&mut choice);
        self.picked = Some(choice);
        self.read_draft()
    }

    /// A model row of a vendor's group; another vendor resets the model and effort first.
    pub fn pick_model(&mut self, vendor: VendorKind, model: &str) -> Vec<ComposerCommand> {
        self.pick(|c| {
            if c.vendor != Some(vendor) {
                c.vendor = Some(vendor);
                c.effort.clear();
                c.permission_mode.clear();
            }
            model.clone_into(&mut c.model);
        })
    }

    pub fn pick_effort(&mut self, effort: &str) -> Vec<ComposerCommand> {
        self.pick(|c| effort.clone_into(&mut c.effort))
    }

    pub fn pick_draft_mode(&mut self, mode: &str) -> Vec<ComposerCommand> {
        self.pick(|c| mode.clone_into(&mut c.permission_mode))
    }

    /// A folder of the draft's workspace, one the host listed as usable.
    pub fn pick_root(&mut self, root: &str) -> Vec<ComposerCommand> {
        if !self.draft.as_ref().is_some_and(|d| d.usable_roots.iter().any(|r| r == root)) {
            return Vec::new();
        }
        self.pick(|c| root.clone_into(&mut c.root_name))
    }

    // ---- writes ----

    /// Marks a write of the shown target in flight. `None` when one already is.
    fn begin(&mut self, op: Op, text: &str) -> Option<()> {
        let key = self.key()?;
        if self.inflight.contains_key(&key) {
            return None;
        }
        self.error = None;
        self.banner_error = None;
        self.pending_line = None;
        self.note = None;
        self.inflight.insert(key, Inflight { op, text: text.to_owned() });
        Some(())
    }

    /// The call a transient failure left to repeat, if this submit is that call again: the same op under the same
    /// command id, whatever the host's state says now (the host dedupes by id, and a Send is not a Steer to it). A
    /// start has no text in its identity, so only the target must match; a send or steer must carry the same text.
    fn retry_of(&self, key: &str, text: &str) -> Option<(Op, String)> {
        let r = self.retry.as_ref().filter(|r| r.key == key)?;
        let fits = match r.op {
            Op::Start => self.draft.is_some(),
            _ => r.text == text,
        };
        fits.then(|| (r.op, r.command_id.clone()))
    }

    /// Whether Enter would send this text now: the host's state allows it, or it is the repeat of a call that was lost.
    pub fn can_submit(&self, text: &str) -> bool {
        let Some(key) = self.key() else { return false };
        !self.busy() && !text.trim().is_empty() && (self.retry_of(&key, text.trim_end()).is_some() || self.action().is_some())
    }

    /// Enter or the Send button. `None` when the composer cannot submit now; the text stays where it is.
    pub fn submit(&mut self, text: &str, fresh: &str) -> Option<ComposerCommand> {
        let key = self.key()?;
        if self.busy() || text.trim().is_empty() {
            return None;
        }
        let (op, command_id) = match self.retry_of(&key, text.trim_end()) {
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
        if !prompt_fits(text) {
            self.error = Some((key, PROMPT_TOO_LONG.to_owned()));
            return None;
        }
        let text = text.trim_end().to_owned();
        let command = match (&self.target, op) {
            (Target::Draft(ws), Op::Start) => ComposerCommand::Start { command_id, spec: self.start_spec(ws), text, requester: 0 },
            (Target::Session(id), Op::Steer) => ComposerCommand::Steer { command_id, session_id: id.clone(), text },
            (Target::Session(id), Op::Queue) => ComposerCommand::QueuePrompt { command_id, session_id: id.clone(), text },
            (Target::Session(id), Op::Send) => ComposerCommand::Send { command_id, session_id: id.clone(), text },
            _ => return None,
        };
        let held = match &command {
            ComposerCommand::Start { text, .. }
            | ComposerCommand::Send { text, .. }
            | ComposerCommand::Steer { text, .. }
            | ComposerCommand::QueuePrompt { text, .. } => text.clone(),
            _ => String::new(),
        };
        self.begin(op, &held)?;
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

    fn session_write(&mut self, op: Op, fresh: &str, build: impl FnOnce(String, String) -> ComposerCommand) -> Option<ComposerCommand> {
        let Target::Session(id) = self.target.clone() else { return None };
        self.begin(op, "")?;
        Some(build(fresh.to_owned(), id))
    }

    /// The Stop button.
    pub fn interrupt(&mut self, fresh: &str) -> Option<ComposerCommand> {
        if !self.working() {
            return None;
        }
        self.session_write(Op::Interrupt, fresh, |command_id, session_id| ComposerCommand::Interrupt { command_id, session_id })
    }

    /// The banner's Resume: the host resumes the stopped session on its stored handle. `None` unless the session is stopped and the
    /// host says it is resumable, or while any write of this session is in flight, so a second click sends nothing.
    pub fn resume(&mut self, fresh: &str) -> Option<ComposerCommand> {
        if !self.can_resume() {
            return None;
        }
        self.session_write(Op::Resume, fresh, |command_id, session_id| ComposerCommand::Resume { command_id, session_id })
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

    /// A mode the host offered for this session.
    pub fn set_mode(&mut self, mode: &str, fresh: &str) -> Option<ComposerCommand> {
        let offered = self.host.as_ref().is_some_and(|h| !h.mode_chip.read_only && h.modes.iter().any(|m| m.id == mode));
        if !offered {
            return None;
        }
        let mode = mode.to_owned();
        self.session_write(Op::SetMode, fresh, |command_id, session_id| ComposerCommand::SetMode { command_id, session_id, mode })
    }

    /// A model the host offered for this session's vendor; an empty one is the vendor's default.
    pub fn set_model(&mut self, model: &str, fresh: &str) -> Option<ComposerCommand> {
        let vendor = self.info().and_then(|i| i.vendor);
        let offered = self.models.as_ref().is_some_and(|d| {
            d.groups
                .iter()
                .filter(|g| Some(g.vendor) == vendor && g.reason.is_empty())
                .any(|g| g.rows.iter().chain(&g.more).any(|r| if model.is_empty() { r.is_default } else { r.id == model }))
        });
        if !offered {
            return None;
        }
        let model = model.to_owned();
        self.session_write(Op::SetModel, fresh, |command_id, session_id| ComposerCommand::SetModel { command_id, session_id, model })
    }

    /// A model id the user typed ("Custom model…"): the host decides whether the session takes it.
    pub fn set_custom_model(&mut self, model: &str, fresh: &str) -> Option<ComposerCommand> {
        let model = model.trim();
        if model.is_empty() || self.info().is_none() {
            return None;
        }
        let model = model.to_owned();
        self.session_write(Op::SetModel, fresh, |command_id, session_id| ComposerCommand::SetModel { command_id, session_id, model })
    }

    /// An effort level the host offered for this session, while it takes a change; an empty one is Auto.
    pub fn set_effort(&mut self, effort: &str, fresh: &str) -> Option<ComposerCommand> {
        let offered = self.host.as_ref().is_some_and(|h| !h.effort_chip.read_only && h.effort_options.iter().any(|l| l.id == effort));
        if !offered {
            return None;
        }
        let effort = effort.to_owned();
        self.session_write(Op::SetEffort, fresh, |command_id, session_id| ComposerCommand::SetEffort { command_id, session_id, effort })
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
                if matches!(op, Op::Send | Op::Steer | Op::Queue) {
                    self.forget(session_id, &held.text);
                    effect.clear = Some((session_id.to_owned(), held.text));
                }
                // What changed is read at once; the topic's signal would come anyway, a moment later.
                if self.target == Target::Session(session_id.to_owned()) {
                    effect.commands = self.signal();
                }
            }
            Err(failure) => self.failed(session_id, op, &failure),
        }
        effect
    }

    /// A draft's start answered. A started session opens; when its first send failed the text moves to it and the
    /// failure shows there, so one more Enter sends.
    pub fn on_started(&mut self, draft_key: &str, result: Result<Started, RpcFailure>) -> Effect {
        let mut effect = Effect::default();
        let Some(held) = self.settle_write(draft_key, Op::Start) else { return effect };
        // The new session opens only if the draft is still what the user looks at.
        let shown = self.key().as_deref() == Some(draft_key);
        match result {
            Err(failure) => self.failed(draft_key, Op::Start, &failure),
            Ok(Started { session_id, sent: Ok(()), .. }) => {
                self.forget(draft_key, &held.text);
                effect.clear = Some((draft_key.to_owned(), held.text));
                effect.select = shown.then_some(session_id);
            }
            Ok(Started { session_id, command_id, sent: Err(failure) }) => {
                self.error = Some((session_id.clone(), failure.code.clone()));
                // The start is done; what may repeat is its first send, under the id the link gave it.
                self.retry = is_transient(&failure.code).then(|| Retry {
                    key: session_id.clone(),
                    op: Op::Send,
                    text: held.text.clone(),
                    command_id: start_send_id(&command_id),
                });
                self.stash.remove(draft_key);
                effect.clear = Some((draft_key.to_owned(), held.text.clone()));
                effect.select = shown.then(|| session_id.clone());
                effect.handoff = Some(Handoff { session_id, text: held.text, error: self.error.take(), retry: self.retry.take() });
            }
        }
        effect
    }

    /// Takes over what a draft's composer hands on, or what a dropped pane left behind. When this composer shows the
    /// session already, its input is live and the stash is not read again: the text is returned for the view to put in.
    pub fn adopt(&mut self, handoff: Handoff) -> Option<String> {
        self.error = handoff.error;
        self.retry = handoff.retry;
        if self.target == Target::Session(handoff.session_id.clone()) {
            return Some(handoff.text).filter(|text| !text.is_empty());
        }
        self.stash.insert(handoff.session_id, handoff.text);
        None
    }

    /// True while a write waits for the host's answer.
    pub fn writing(&self) -> bool {
        !self.inflight.is_empty()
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
        (error.is_some() || retry.is_some()).then(|| Handoff { session_id: session_id.to_owned(), text, error, retry })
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
            self.retry = Some(Retry { key, op, text: text.clone(), command_id: command_id.clone() });
        }
    }

    /// The connection was lost and came back: nothing sent before it will answer, so no write stays in flight.
    pub fn reconnected(&mut self) {
        self.inflight.clear();
        self.resuming.clear();
        self.pending_line = None;
        self.pending = 0;
        self.dirty = false;
        self.settling = false;
    }
}
