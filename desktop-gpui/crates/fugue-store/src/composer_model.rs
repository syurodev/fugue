//! The composer's state and every transition on it (FUG-413). It holds no GPUI and makes no call: each transition
//! returns the commands the store must send, so every rule is a plain test.
//!
//! The host holds the rules (FUG-396, FUG-402): this state keeps what the host does not, the typed text of the
//! targets the user left (`stash`), the one write in flight per target, the failure to show, and the user's pick
//! in a draft. What the composer may do comes from the host's answers: `GetComposerState` for an open session (its Enter
//! action, the reason when blocked, the session's facts, the prompts the host holds), `GetDraftComposer` for a new one.
//!
//! The typed text stays with the view until the host accepts: `submit` returns a command and keeps the text out of
//! any state except the in-flight record (needed to move it to the new session when a start succeeded but its
//! first send failed). Reads of a session are coalesced like the tree's: one round at a time, answers older than
//! the newest applied are dropped, and a signal during a round asks for one more after `SETTLE`.

use std::collections::{HashMap, HashSet};

use crate::attach_model::Tray;
pub use crate::composer_effect::{Effect, Handoff, Op};
pub(crate) use crate::composer_effect::{Inflight, Retry};
use crate::composer_stop::Delivery;
use fugue_hostlink::{Choice, ComposerCommand, Draft, Enter, QueuedPrompt, RpcFailure, SessionComposer, SessionInfo};

/// What the composer works on.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Target {
    #[default]
    None,
    Session(String),
    /// A new session in this workspace.
    Draft(String),
}

impl Target {
    /// The key the typed text and the in-flight write are kept under.
    pub fn key(&self) -> Option<String> {
        match self {
            Self::None => None,
            Self::Session(id) => Some(id.clone()),
            Self::Draft(workspace) => Some(format!("draft:{workspace}")),
        }
    }
}

/// What Enter does now, as the host says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Send,
    /// The turn works: the text goes into it.
    Steer,
    /// The host holds the prompt and sends it when the turn ends.
    Queue,
    /// A draft: start the session, then send the first prompt.
    Start,
}

#[derive(Default)]
pub struct ComposerState {
    pub(crate) target: Target,
    pub(crate) host: Option<SessionComposer>,
    pub(crate) host_seq: u64,
    /// A failed read of the session (no held answer to draw).
    pub(crate) read_failed: bool,
    pub(crate) draft: Option<Draft>,
    pub(crate) draft_seq: u64,
    /// The user's choice in the draft; `None` until one is made, then the host computes against it.
    pub(crate) picked: Option<Choice>,
    /// The model menu of an open session, read on demand from the draft composer of its workspace and vendor.
    pub(crate) models: Option<Draft>,
    pub(crate) models_seq: u64,
    pub(crate) label_asked: Option<String>,
    pub(crate) inflight: HashMap<String, Inflight>,
    /// Sessions with a Stop in flight. It is kept apart from the writes: a send that takes long must not hold it.
    pub(crate) stops: HashSet<String>,
    /// Those of `stops` pressed while a Send was on its way and no turn ran yet.
    pub(crate) early_stops: HashSet<String>,
    /// The last Send of each session that may still be on its way to the vendor (`composer_stop.rs`).
    pub(crate) deliveries: HashMap<String, Delivery>,
    pub(crate) error: Option<(String, String)>,
    /// The failure of the stopped banner's Resume or Close, with its session: shown in the banner, not above the input.
    pub(crate) banner_error: Option<(String, String, Option<String>)>,
    /// The host's sentence for the refusal of a write, kept until that write's failure is applied.
    pub(crate) pending_line: Option<(String, String)>,
    /// The host's sentence for the failure behind `error`, with its session.
    pub(crate) said: Option<(String, String)>,
    /// The message the last failure of a Send now was about.
    pub(crate) hurried: Option<String>,
    /// Sessions whose Resume the host accepted: Resume stays pending, and every write refused, until a state read shows the
    /// session no longer stopped (the count is how many answers are still waited for, the first may predate the accept).
    pub(crate) resuming: HashMap<String, u8>,
    /// A choice for a draft that is not shown yet: given to it once its target is shown, dropped if another target is.
    pub(crate) pending_seed: Option<(Target, Choice)>,
    /// The host's line for the last cancel of a prompt, with the session it belongs to.
    pub(crate) note: Option<(String, String)>,
    pub(crate) retry: Option<Retry>,
    /// Typed text of the targets the user left.
    pub(crate) stash: HashMap<String, String>,
    /// Attached files by draft key (`composer_files.rs`).
    pub(crate) files: HashMap<String, Tray>,
    pub(crate) pending: usize,
    pub(crate) dirty: bool,
    pub(crate) settling: bool,
    pub(crate) settling_requested: bool,
}

impl ComposerState {
    pub fn target(&self) -> &Target {
        &self.target
    }

    /// The key of the shown target.
    pub fn key(&self) -> Option<String> {
        self.target.key()
    }

    /// The open session's facts, from the host's composer state.
    pub fn info(&self) -> Option<&SessionInfo> {
        self.host.as_ref().map(|h| &h.session)
    }

    /// Whether a turn of the open session runs.
    pub fn is_running(&self) -> bool {
        self.info().is_some_and(|info| is_working(&info.state))
    }

    pub fn host(&self) -> Option<&SessionComposer> {
        self.host.as_ref()
    }

    pub fn draft(&self) -> Option<&Draft> {
        self.draft.as_ref()
    }

    pub fn models(&self) -> Option<&Draft> {
        self.models.as_ref()
    }

    /// True while a write of the shown target is in flight: every button is disabled and the text is kept.
    pub fn busy(&self) -> bool {
        self.key().is_some_and(|k| self.inflight.contains_key(&k) || self.resuming.contains_key(&k) || self.stops.contains(&k))
    }

    pub fn busy_with(&self, op: Op) -> bool {
        self.key().is_some_and(|k| {
            self.inflight.get(&k).is_some_and(|f| f.op == op)
                || (op == Op::Resume && self.resuming.contains_key(&k))
                || (op == Op::Interrupt && self.stops.contains(&k))
        })
    }

    /// The failure to show for the shown target: the host's code, which `failure_text` words.
    pub fn error(&self) -> Option<&str> {
        let key = self.key()?;
        self.error.as_ref().filter(|(k, _)| *k == key).map(|(_, code)| code.as_str())
    }

    /// Closes the composer's own failure line; the stopped banner's failure stays (`dismiss_banner_error`).
    pub fn dismiss_error(&mut self) {
        self.error = None;
        self.said = None;
    }

    /// What Enter does, or `None` when the composer cannot send (not read yet, or the host blocked it). The host decides;
    /// nothing here looks at a state or a vendor.
    pub fn action(&self) -> Option<Action> {
        match &self.target {
            Target::None => None,
            Target::Draft(_) => self.draft.as_ref().filter(|d| !d.send_blocked).map(|_| Action::Start),
            Target::Session(_) => match self.host.as_ref()?.enter {
                Enter::Send => Some(Action::Send),
                Enter::Steer => Some(Action::Steer),
                Enter::Queue => Some(Action::Queue),
                Enter::Blocked => None,
            },
        }
    }

    /// The host's sentence for a blocked Enter (the tooltip of the disabled button).
    pub fn blocked_reason(&self) -> Option<&str> {
        let host = self.host.as_ref().filter(|h| h.enter == Enter::Blocked && !h.blocked_reason.is_empty())?;
        matches!(self.target, Target::Session(_)).then_some(host.blocked_reason.as_str())
    }

    /// The host's line about prompts it dropped without sending, or about a cancel that found nothing to drop.
    pub fn queue_notice(&self) -> Option<&str> {
        let Target::Session(id) = &self.target else { return None };
        let note = self.note.as_ref().filter(|(k, _)| k == id).map(|(_, text)| text.as_str());
        note.or_else(|| self.host.as_ref().map(|h| h.queue_notice.as_str()).filter(|text| !text.is_empty()))
    }

    /// The host's line for a cancel that dropped nothing.
    pub fn on_note(&mut self, session_id: &str, text: String) {
        self.note = Some((session_id.to_owned(), text));
    }

    /// The prompts the host holds for this session, oldest first, and the most it holds.
    pub fn queue(&self) -> &[QueuedPrompt] {
        self.host.as_ref().map_or(&[], |h| h.queue.as_slice())
    }

    /// The line above a composer that cannot send, from the host.
    pub fn locked_text(&self) -> Option<&str> {
        self.host.as_ref().filter(|h| h.stopped && !h.send_resumes).map(|h| h.locked_text.as_str())
    }

    /// The host holds the prompt before the vendor starts it.
    pub fn queued(&self) -> bool {
        self.info().is_some_and(|i| is_working(&i.state) && i.activity == "queued")
    }

    /// A turn runs.
    pub fn working(&self) -> bool {
        self.info().is_some_and(|i| is_working(&i.state) || i.own_turn)
    }

    // ---- target ----

    /// Shows another target. `current_key` and `text` are what the view's input holds: its text is kept under its key and
    /// the text kept for the new one is returned (`None` when the input already shows this key). Returns the commands that read the new target.
    pub fn show(&mut self, target: Target, current_key: Option<&str>, text: &str) -> (Option<String>, Vec<ComposerCommand>) {
        let new_key = target.key();
        if let Some(old) = current_key.filter(|k| Some(*k) != new_key.as_deref()) {
            if !text.is_empty() {
                self.stash.insert(old.to_owned(), text.to_owned());
            }
        }
        let restored = if current_key == new_key.as_deref() {
            None
        } else {
            Some(new_key.as_ref().and_then(|k| self.stash.remove(k)).unwrap_or_default())
        };
        let mut commands = Vec::new();
        if target != self.target {
            self.target = target;
            self.host = None;
            self.read_failed = false;
            self.draft = None;
            self.picked = None;
            self.models = None;
            self.label_asked = None;
            self.pending = 0;
            self.dirty = false;
            self.settling = false;
            match &self.target {
                Target::Session(id) => commands.push(self.read_session(&id.clone())),
                Target::Draft(ws) => {
                    commands.push(ComposerCommand::ReadDraft { workspace_id: ws.clone(), choice: None, session_id: None, requester: 0 })
                }
                Target::None => {}
            }
            commands.extend(self.take_pending_seed());
        }
        (restored, commands)
    }

    fn read_session(&mut self, id: &str) -> ComposerCommand {
        self.pending += 1;
        ComposerCommand::ReadSession { session_id: id.to_owned() }
    }

    // ---- reads ----

    /// The `vendor-sessions` signal: the session may have changed. One round at a time.
    pub fn signal(&mut self) -> Vec<ComposerCommand> {
        let Target::Session(id) = self.target.clone() else { return Vec::new() };
        if self.pending > 0 || self.settling {
            self.dirty = true;
            return Vec::new();
        }
        vec![self.read_session(&id)]
    }

    fn finish_one(&mut self) {
        self.pending = self.pending.saturating_sub(1);
        if self.pending == 0 && self.dirty && !self.settling {
            self.settling = true;
            self.settling_requested = true;
        }
    }

    /// True once when a settle wait must start; the store arms its timer and calls `settled` when it fires.
    pub fn take_settle(&mut self) -> bool {
        std::mem::take(&mut self.settling_requested)
    }

    pub fn settled(&mut self) -> Vec<ComposerCommand> {
        self.settling = false;
        match self.target.clone() {
            Target::Session(id) if self.pending == 0 && self.dirty => {
                self.dirty = false;
                vec![self.read_session(&id)]
            }
            _ => Vec::new(),
        }
    }

    /// What the composer may do answered. An answer for another session or older than the newest applied is dropped.
    pub fn on_state(&mut self, seq: u64, session_id: &str, result: Result<SessionComposer, RpcFailure>) {
        if self.target != Target::Session(session_id.to_owned()) {
            return;
        }
        self.finish_one();
        if seq <= self.host_seq {
            return;
        }
        self.note_resume_answer(session_id, result.as_ref().ok());
        self.host_seq = seq;
        match result {
            Ok(host) => {
                // The turn runs, so the unanswered Send arrived: from here the state says when Stop is offered.
                if is_working(&host.session.state) {
                    self.seen_running(session_id);
                }
                self.host = Some(host);
                self.read_failed = false;
            }
            // A failure takes its number too, so an older success cannot cover it; the last answer stays on screen.
            Err(_) => self.read_failed = self.host.is_none(),
        }
    }

    pub fn read_failed(&self) -> bool {
        self.read_failed
    }

    /// A draft answered, for the draft being shown or for the model menu of the session being shown. The host says
    /// "ask again" with a loading group, and a choice whose effort the model does not offer is reset to Auto.
    pub fn on_draft(&mut self, seq: u64, workspace_id: &str, result: Result<Box<Draft>, RpcFailure>) -> Vec<ComposerCommand> {
        let Ok(draft) = result else { return Vec::new() };
        let draft = *draft;
        match &self.target {
            Target::Draft(ws) if ws == workspace_id => {
                if seq <= self.draft_seq {
                    return Vec::new();
                }
                self.draft_seq = seq;
                let reset = !draft.effort_reset_note.is_empty() && !draft.choice.effort.is_empty();
                let next = reset.then(|| Choice { effort: String::new(), ..draft.choice.clone() });
                self.draft = Some(draft);
                match next {
                    Some(choice) => {
                        self.picked = Some(choice.clone());
                        vec![ComposerCommand::ReadDraft {
                            workspace_id: workspace_id.to_owned(),
                            choice: Some(choice),
                            session_id: None,
                            requester: 0,
                        }]
                    }
                    None => Vec::new(),
                }
            }
            Target::Session(_) if self.info().is_some_and(|i| i.workspace_id == workspace_id) && seq > self.models_seq => {
                self.models_seq = seq;
                self.models = Some(draft);
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    /// The draft is read again: the menu opened, or the host said a listing runs.
    pub fn read_draft(&self) -> Vec<ComposerCommand> {
        match &self.target {
            Target::Draft(ws) => {
                vec![ComposerCommand::ReadDraft { workspace_id: ws.clone(), choice: self.picked.clone(), session_id: None, requester: 0 }]
            }
            _ => Vec::new(),
        }
    }

    /// The model menu of the open session: the host's groups for its workspace and vendor.
    pub fn read_models(&self) -> Vec<ComposerCommand> {
        let (Target::Session(id), Some(info)) = (&self.target, self.info()) else { return Vec::new() };
        let choice =
            Choice { vendor: info.vendor, model: info.model.clone(), workspace_id: info.workspace_id.clone(), ..Choice::default() };
        vec![ComposerCommand::ReadDraft {
            workspace_id: info.workspace_id.clone(),
            choice: Some(choice),
            session_id: Some(id.clone()),
            requester: 0,
        }]
    }
}

/// States in which a turn still runs: Stop is offered.
pub(crate) fn is_working(state: &str) -> bool {
    matches!(state, "running" | "awaiting_approval")
}
