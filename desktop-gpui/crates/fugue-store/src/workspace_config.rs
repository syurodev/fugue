//! The workspace-configuration store: a GPUI model over `WorkspaceConfigState` that sends the settings screen's
//! reads and writes to the link and folds the answers back in. State and transitions are in
//! `workspace_config_model.rs`, wording in `settings_errors.rs`.
//!
//! The text of a configuration passes through here only as the argument of a save or a validation, moved into
//! the command; the store keeps the host's copy (in the detail) and nothing the user typed.

use fugue_hostlink::{Command, Decision, Handle, WorkspaceConfigCommand, WorkspaceConfigUpdate};
use gpui::{Context, EventEmitter};

use crate::workspace_config_model::{Op, Read, WorkspaceConfigState};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkspaceConfigEvent {
    /// A write came back. `ok` is false for a refusal, for issues the host found and for a stale hash.
    Settled { op: Op, ok: bool },
}

pub struct WorkspaceConfigStore {
    state: WorkspaceConfigState,
    /// `None` in demo mode and when the link thread did not start.
    host: Option<Handle>,
    /// A view asked to read once; from then on the link coming back reads again.
    wanted: bool,
}

impl EventEmitter<WorkspaceConfigEvent> for WorkspaceConfigStore {}

impl WorkspaceConfigStore {
    pub fn new(host: Option<Handle>) -> Self {
        Self { state: WorkspaceConfigState::default(), host, wanted: false }
    }

    pub fn state(&self) -> &WorkspaceConfigState {
        &self.state
    }

    fn send(&self, command: WorkspaceConfigCommand) -> bool {
        self.host.as_ref().is_some_and(|host| host.send(Command::WorkspaceConfig(command)))
    }

    fn run(&self, reads: Vec<Read>) {
        for read in reads {
            self.send(match read {
                Read::List => WorkspaceConfigCommand::List,
                Read::Detail(workspace_id) => WorkspaceConfigCommand::Detail { workspace_id },
                Read::Effective(workspace_id) => WorkspaceConfigCommand::Effective { workspace_id },
            });
        }
    }

    /// Reads the workspace list and, when one is selected, its configuration again (the old copy is dropped until the
    /// read answers); the first workspace's configuration is read when the list answers. A view calls it when the
    /// settings open and for Retry.
    pub fn open(&mut self, cx: &mut Context<Self>) {
        self.wanted = true;
        let reads = self.state.reopen();
        self.run(reads);
        cx.notify();
    }

    pub fn select(&mut self, workspace_id: &str, cx: &mut Context<Self>) {
        let reads = self.state.select(workspace_id);
        self.run(reads);
        cx.notify();
    }

    /// Asks the host whether `raw_toml` loads. Returns false when nothing was sent.
    pub fn validate(&mut self, raw_toml: String, cx: &mut Context<Self>) -> bool {
        let Some(workspace_id) = self.state.begin_validate(&raw_toml) else {
            cx.notify();
            return false;
        };
        let sent = self.send(WorkspaceConfigCommand::Validate { workspace_id, raw_toml });
        if !sent {
            self.state.fail_validate_to_send();
        }
        cx.notify();
        sent
    }

    /// Saves `raw_toml` on the configuration the open detail holds. Returns false when nothing was sent: no
    /// detail, a change waits for the owner, a write runs or the text is too large.
    pub fn save(&mut self, raw_toml: String, cx: &mut Context<Self>) -> bool {
        let Some(plan) = self.state.begin_save(&raw_toml) else {
            cx.notify();
            return false;
        };
        let command = WorkspaceConfigCommand::Save { workspace_id: plan.workspace_id, expected_hash: plan.expected_hash, raw_toml };
        self.write(command, cx)
    }

    /// `shown_hash` is the hash of the change the card drew (`PendingPolicy::hash`); a different pending change
    /// now on show is refused, and only a redraw follows.
    pub fn confirm(&mut self, shown_hash: &str, cx: &mut Context<Self>) -> bool {
        self.decide(Op::Confirm, Decision::Confirm, shown_hash, cx)
    }

    pub fn reject(&mut self, shown_hash: &str, cx: &mut Context<Self>) -> bool {
        self.decide(Op::Reject, Decision::Reject, shown_hash, cx)
    }

    /// Answers the pending change on show: the command names the change as it was read, so a change that came
    /// after is not answered by it.
    fn decide(&mut self, op: Op, decision: Decision, shown_hash: &str, cx: &mut Context<Self>) -> bool {
        let Some((workspace_id, pending)) = self.state.begin_decide(op, shown_hash) else {
            cx.notify();
            return false;
        };
        self.write(WorkspaceConfigCommand::Decide { workspace_id, pending, decision }, cx)
    }

    fn write(&mut self, command: WorkspaceConfigCommand, cx: &mut Context<Self>) -> bool {
        let sent = self.send(command);
        if !sent {
            self.state.fail_to_send();
        }
        cx.notify();
        sent
    }

    pub fn clear_failure(&mut self, cx: &mut Context<Self>) {
        self.state.clear_failure();
        cx.notify();
    }

    /// The link is Connected again: see `WorkspaceConfigState::reconnected`.
    pub fn reconnected(&mut self, cx: &mut Context<Self>) {
        if self.wanted {
            let reads = self.state.reconnected();
            self.run(reads);
            cx.notify();
        }
    }

    pub fn apply(&mut self, update: WorkspaceConfigUpdate, cx: &mut Context<Self>) {
        let mut settled = None;
        let reads = match update {
            WorkspaceConfigUpdate::Listed { seq, result } => self.state.apply_list(seq, result),
            WorkspaceConfigUpdate::Detail { seq, workspace_id, result } => {
                self.state.apply_detail(seq, &workspace_id, result);
                Vec::new()
            }
            WorkspaceConfigUpdate::Effective { seq, workspace_id, result } => {
                self.state.apply_effective(seq, &workspace_id, result);
                Vec::new()
            }
            WorkspaceConfigUpdate::Validated { seq, workspace_id, result } => {
                self.state.apply_validated(seq, &workspace_id, result);
                Vec::new()
            }
            WorkspaceConfigUpdate::Saved { workspace_id, result } => {
                let awaited = self.state.is_busy(Op::Save);
                let (ok, reads) = self.state.finish_save(&workspace_id, result);
                settled = awaited.then_some((Op::Save, ok));
                reads
            }
            WorkspaceConfigUpdate::Decided { workspace_id, decision, result } => {
                let op = Op::from(decision);
                let awaited = self.state.is_busy(op);
                let (ok, reads) = self.state.finish_decide(&workspace_id, decision, result);
                settled = awaited.then_some((op, ok));
                reads
            }
        };
        self.run(reads);
        if let Some((op, ok)) = settled {
            cx.emit(WorkspaceConfigEvent::Settled { op, ok });
        }
        cx.notify();
    }
}

#[cfg(test)]
#[path = "workspace_config_tests.rs"]
mod tests;
