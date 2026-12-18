//! The composer's writes and picks (FUG-413): submit (send, steer or start by what the host's state says), stop, cancel a
//! queued prompt, switch mode or model, the picks of a draft, and the answers that clear the text only once the host
//! accepted. A continuation of `composer_model.rs`.

use fugue_hostlink::{prompt_fits, Choice, ComposerCommand, RpcFailure, StartSpec, Started, VendorKind};

use crate::composer_model::{Action, ComposerState, Effect, Inflight, Op, Retry, Target};
use crate::composer_words::{is_transient, PROMPT_TOO_LONG};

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

    // ---- writes ----

    fn begin(&mut self, op: Op, text: &str, fresh: &str) -> Option<String> {
        let key = self.key()?;
        if self.inflight.contains_key(&key) {
            return None;
        }
        // A retry of the same call after a lost connection attaches to the original operation.
        let reuse = self.retry.take().filter(|r| r.key == key && r.op == op && r.text == text).map(|r| r.command_id);
        self.error = None;
        self.inflight.insert(key, Inflight { op, text: text.to_owned() });
        Some(reuse.unwrap_or_else(|| fresh.to_owned()))
    }

    /// Enter or the Send button. `None` when the composer cannot submit now; the text stays where it is.
    pub fn submit(&mut self, text: &str, fresh: &str) -> Option<ComposerCommand> {
        let action = self.action()?;
        if self.busy() || text.trim().is_empty() {
            return None;
        }
        if !prompt_fits(text) {
            self.error = self.key().map(|k| (k, PROMPT_TOO_LONG.to_owned()));
            return None;
        }
        let text = text.trim_end().to_owned();
        let op = match action {
            Action::Send => Op::Send,
            Action::Steer => Op::Steer,
            Action::Start => Op::Start,
        };
        let command_id = self.begin(op, &text, fresh)?;
        Some(match (&self.target, action) {
            (Target::Draft(ws), _) => ComposerCommand::Start { command_id, spec: self.start_spec(ws), text },
            (Target::Session(id), Action::Steer) => ComposerCommand::Steer { command_id, session_id: id.clone(), text },
            (Target::Session(id), _) => ComposerCommand::Send { command_id, session_id: id.clone(), text },
            (Target::None, _) => return None,
        })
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
        let command_id = self.begin(op, "", fresh)?;
        Some(build(command_id, id))
    }

    /// The Stop button.
    pub fn interrupt(&mut self, fresh: &str) -> Option<ComposerCommand> {
        if !self.working() {
            return None;
        }
        self.session_write(Op::Interrupt, fresh, |command_id, session_id| ComposerCommand::Interrupt { command_id, session_id })
    }

    /// Cancel on the queued line.
    pub fn cancel_queued(&mut self, fresh: &str) -> Option<ComposerCommand> {
        if !self.queued() {
            return None;
        }
        self.session_write(Op::CancelQueued, fresh, |command_id, session_id| ComposerCommand::CancelQueued { command_id, session_id })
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
        let vendor = self.info.as_ref().and_then(|i| i.vendor);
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

    fn settle_write(&mut self, key: &str, op: Op) -> Option<Inflight> {
        let held = self.inflight.get(key).is_some_and(|f| f.op == op);
        held.then(|| self.inflight.remove(key)).flatten()
    }

    fn failed(&mut self, key: &str, failure: &RpcFailure) {
        self.error = Some((key.to_owned(), failure.code.clone()));
        if !is_transient(&failure.code) {
            self.retry = None;
        }
    }

    /// A send, steer, stop, cancel or mode or model switch answered. The text is cleared only when the host accepted.
    pub fn on_written(&mut self, op: Op, session_id: &str, result: Result<(), RpcFailure>) -> Effect {
        let mut effect = Effect::default();
        if self.settle_write(session_id, op).is_none() {
            return effect;
        }
        match result {
            Ok(()) => {
                self.retry = None;
                if self.error.as_ref().is_some_and(|(k, _)| k == session_id) {
                    self.error = None;
                }
                if matches!(op, Op::Send | Op::Steer) {
                    self.stash.remove(session_id);
                    if self.target == Target::Session(session_id.to_owned()) {
                        self.just_cleared = Some(session_id.to_owned());
                    }
                    effect.clear = Some(session_id.to_owned());
                }
                // What changed is read at once; the topic's signal would come anyway, a moment later.
                if self.target == Target::Session(session_id.to_owned()) {
                    effect.commands = self.signal();
                }
            }
            Err(failure) => self.failed(session_id, &failure),
        }
        effect
    }

    /// A draft's start answered. A started session opens; when its first send failed the text moves to it and the
    /// failure shows there, so one more Enter sends.
    pub fn on_started(&mut self, draft_key: &str, result: Result<Started, RpcFailure>) -> Effect {
        let mut effect = Effect::default();
        let Some(held) = self.settle_write(draft_key, Op::Start) else { return effect };
        match result {
            Err(failure) => self.failed(draft_key, &failure),
            Ok(Started { session_id, sent: Ok(()) }) => {
                self.stash.remove(draft_key);
                if self.key().as_deref() == Some(draft_key) {
                    self.just_cleared = Some(draft_key.to_owned());
                }
                effect.clear = Some(draft_key.to_owned());
                effect.select = Some(session_id);
            }
            Ok(Started { session_id, sent: Err(failure) }) => {
                self.error = Some((session_id.clone(), failure.code.clone()));
                if self.key().as_deref() == Some(draft_key) {
                    self.carry = Some(session_id.clone());
                } else {
                    self.stash.insert(session_id.clone(), held.text);
                    self.stash.remove(draft_key);
                }
                effect.select = Some(session_id);
            }
        }
        effect
    }

    /// Remembers the call a transient failure may repeat: the store calls this with the id it sent.
    pub fn remember(&mut self, command: &ComposerCommand) {
        let (op, command_id, text) = match command {
            ComposerCommand::Send { command_id, text, .. } => (Op::Send, command_id, text),
            ComposerCommand::Steer { command_id, text, .. } => (Op::Steer, command_id, text),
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
        self.pending = 0;
        self.dirty = false;
        self.settling = false;
    }
}
