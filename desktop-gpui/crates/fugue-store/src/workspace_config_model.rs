//! The workspace-configuration state and its transitions, ported from `desktop/src/renderer/modules/settings/
//! WorkspaceConfig.tsx`, `RawTomlEditor.tsx`, `PolicyConfirmCard.tsx` and `settingsModel.ts`. It holds no GPUI and
//! makes no call: a transition returns the reads the store should send, so each rule is a plain test.
//!
//! A write needs the detail it was made on: its hash is what the host compares, and a pending policy change
//! is answered by the hash it was read with. A detail that failed to load leaves nothing to write on, and a
//! save is refused while a change waits for the owner, so it cannot route around the confirmation.

use fugue_hostlink::{
    ConfigIssue, Decision, EffectiveConfig, PendingPolicy, RpcFailure, SaveOutcome, WorkspaceDetail, WorkspaceSummary, MAX_SAVE_BYTES,
};

use crate::settings_errors::{workspace_read_words, workspace_words, WORKSPACE_CONFIG_CHANGED};

/// A write. One at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Save,
    Confirm,
    Reject,
}

impl From<Decision> for Op {
    fn from(decision: Decision) -> Self {
        match decision {
            Decision::Confirm => Self::Confirm,
            Decision::Reject => Self::Reject,
        }
    }
}

/// A read the store should send.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Read {
    List,
    Detail(String),
    Effective(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failed {
    pub op: Op,
    pub message: String,
    /// The configuration changed under the write; the current one is being read.
    pub stale: bool,
}

/// What a save needs to leave the app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavePlan {
    pub workspace_id: String,
    pub expected_hash: String,
}

#[derive(Clone, Debug, Default)]
pub struct WorkspaceConfigState {
    pub workspaces: Vec<WorkspaceSummary>,
    pub list_loaded: bool,
    pub list_error: Option<String>,
    pub selected: Option<String>,
    pub detail: Option<WorkspaceDetail>,
    pub detail_error: Option<String>,
    pub effective: Option<EffectiveConfig>,
    pub effective_error: Option<String>,
    /// The issues of the last validation or refused save; `Some(empty)` means the text loads.
    pub issues: Option<Vec<ConfigIssue>>,
    pub validate_error: Option<String>,
    pub validating: bool,
    pub busy: Option<Op>,
    pub failure: Option<Failed>,
    /// Rises whenever the detail is replaced by the host's, so an editor is built again from the new text.
    pub generation: u64,
    list_seq: u64,
    detail_seq: u64,
    effective_seq: u64,
    validate_seq: u64,
}

/// The workspace the screen opens on: the chosen one while it still exists, else the first.
pub fn resolve_workspace_id<'a>(chosen: Option<&str>, workspaces: &'a [WorkspaceSummary]) -> Option<&'a str> {
    chosen.and_then(|id| workspaces.iter().find(|w| w.id == id)).or_else(|| workspaces.first()).map(|w| w.id.as_str())
}

impl WorkspaceConfigState {
    pub fn pending(&self) -> Option<&PendingPolicy> {
        self.detail.as_ref().and_then(|d| d.pending.as_ref())
    }

    /// Whether Confirm may be offered: a change is pending, no write runs and the whole change is on show. When a
    /// change is cut or too long to list the owner can only reject it.
    pub fn can_confirm(&self) -> bool {
        self.busy.is_none() && self.pending().is_some_and(PendingPolicy::fully_shown)
    }

    /// The screen is opened again: what the last visit left on show may be old, so it is dropped and read again.
    /// Until the read answers nothing is pending (nothing can be confirmed), and a failed read says so. A write
    /// still in flight keeps what it was made on.
    pub fn reopen(&mut self) -> Vec<Read> {
        let mut reads = vec![Read::List];
        let Some(id) = self.selected.clone() else { return reads };
        if self.busy.is_some() {
            return reads;
        }
        self.detail = None;
        self.effective = None;
        self.detail_error = None;
        self.effective_error = None;
        self.issues = None;
        self.validate_error = None;
        self.validating = false;
        self.failure = None;
        reads.extend(Self::reads_of(&id));
        reads
    }

    pub fn is_busy(&self, op: Op) -> bool {
        self.busy == Some(op)
    }

    fn reads_of(id: &str) -> Vec<Read> {
        vec![Read::Detail(id.to_owned()), Read::Effective(id.to_owned())]
    }

    /// Opens the workspace `id`, which must be in the list, and clears what was shown of the last. Refused while
    /// a write runs. Choosing the open workspace reads it again.
    pub fn select(&mut self, id: &str) -> Vec<Read> {
        if self.busy.is_some() || !self.workspaces.iter().any(|w| w.id == id) {
            return Vec::new();
        }
        if self.selected.as_deref() != Some(id) {
            self.selected = Some(id.to_owned());
            self.detail = None;
            self.effective = None;
            self.issues = None;
            self.validate_error = None;
            self.validating = false;
            self.failure = None;
        }
        self.detail_error = None;
        self.effective_error = None;
        Self::reads_of(id)
    }

    pub fn apply_list(&mut self, seq: u64, result: Result<Vec<WorkspaceSummary>, RpcFailure>) -> Vec<Read> {
        if seq < self.list_seq {
            return Vec::new();
        }
        self.list_seq = seq;
        match result {
            Ok(list) => {
                self.workspaces = list;
                self.list_loaded = true;
                self.list_error = None;
            }
            Err(failure) => {
                self.list_error = Some(workspace_read_words("workspace list", &failure.code));
                return Vec::new();
            }
        }
        match resolve_workspace_id(self.selected.as_deref(), &self.workspaces).map(str::to_owned) {
            Some(id) if self.selected.as_deref() == Some(id.as_str()) => Vec::new(),
            Some(id) => {
                // The chosen workspace is gone (or none was chosen): the screen moves to the first.
                self.select(&id)
            }
            None => {
                self.selected = None;
                self.detail = None;
                self.effective = None;
                Vec::new()
            }
        }
    }

    pub fn apply_detail(&mut self, seq: u64, id: &str, result: Result<Box<WorkspaceDetail>, RpcFailure>) -> bool {
        if self.selected.as_deref() != Some(id) || seq < self.detail_seq {
            return false;
        }
        self.detail_seq = seq;
        match result {
            Ok(detail) => {
                self.detail = Some(*detail);
                self.detail_error = None;
                self.generation += 1;
            }
            // Nothing is left to write on: a failed read drops the detail rather than keep its hash.
            Err(failure) => {
                self.detail = None;
                self.detail_error = Some(workspace_read_words("workspace", &failure.code));
            }
        }
        true
    }

    pub fn apply_effective(&mut self, seq: u64, id: &str, result: Result<EffectiveConfig, RpcFailure>) -> bool {
        if self.selected.as_deref() != Some(id) || seq < self.effective_seq {
            return false;
        }
        self.effective_seq = seq;
        match result {
            Ok(effective) => {
                self.effective = Some(effective);
                self.effective_error = None;
            }
            Err(failure) => {
                self.effective = None;
                self.effective_error = Some(workspace_read_words("effective configuration", &failure.code));
            }
        }
        true
    }

    /// Claims a validation of `raw` for the open workspace; returns its id, or `None` when there is nothing to
    /// validate on, one is running or the text is over what can be sent.
    pub fn begin_validate(&mut self, raw: &str) -> Option<String> {
        if self.validating || self.busy.is_some() || self.detail.is_none() {
            return None;
        }
        self.validate_error = None;
        if raw.len() > MAX_SAVE_BYTES {
            self.validate_error = Some(workspace_words(None, fugue_hostlink::CODE_CONFIG_TOO_LARGE));
            return None;
        }
        self.validating = true;
        self.selected.clone()
    }

    /// The validation could not leave the app: nothing was sent.
    pub fn fail_validate_to_send(&mut self) {
        self.validating = false;
        self.validate_error = Some(workspace_words(None, "unavailable"));
    }

    pub fn apply_validated(&mut self, seq: u64, id: &str, result: Result<Vec<ConfigIssue>, RpcFailure>) -> bool {
        if self.selected.as_deref() != Some(id) || seq < self.validate_seq {
            return false;
        }
        self.validate_seq = seq;
        self.validating = false;
        match result {
            Ok(issues) => {
                self.issues = Some(issues);
                self.validate_error = None;
            }
            Err(failure) => self.validate_error = Some(workspace_words(None, &failure.code)),
        }
        true
    }

    /// Claims the write slot to save `raw` on the open detail. Refused while a change waits for the owner, when
    /// there is no detail, or when the text is over what can be sent (that failure is shown).
    pub fn begin_save(&mut self, raw: &str) -> Option<SavePlan> {
        let detail = self.detail.as_ref()?;
        if self.busy.is_some() || self.validating || detail.pending.is_some() {
            return None;
        }
        let plan = SavePlan { workspace_id: detail.id.clone(), expected_hash: detail.config_hash.clone() };
        self.failure = None;
        if raw.len() > MAX_SAVE_BYTES {
            self.failure = Some(Failed {
                op: Op::Save,
                message: workspace_words(Some(Op::Save), fugue_hostlink::CODE_CONFIG_TOO_LARGE),
                stale: false,
            });
            return None;
        }
        self.busy = Some(Op::Save);
        Some(plan)
    }

    /// Claims the write slot to answer the pending change on show. `shown_hash` is the change the owner was
    /// looking at when they answered: if the copy on show has been replaced since, the answer is refused, so
    /// nobody confirms a change they did not see. Returns the workspace and the change as it was read; the host
    /// applies the answer only while that change is still the pending one.
    pub fn begin_decide(&mut self, op: Op, shown_hash: &str) -> Option<(String, PendingPolicy)> {
        let detail = self.detail.as_ref()?;
        let pending = detail.pending.clone()?;
        if self.busy.is_some() || !matches!(op, Op::Confirm | Op::Reject) || pending.hash() != shown_hash {
            return None;
        }
        // The host applies the whole file, so a yes is taken only for a change that was shown whole.
        if op == Op::Confirm && !pending.fully_shown() {
            return None;
        }
        let id = detail.id.clone();
        self.busy = Some(op);
        self.failure = None;
        Some((id, pending))
    }

    /// The write could not leave the app: nothing was sent.
    pub fn fail_to_send(&mut self) {
        if let Some(op) = self.busy {
            self.fail(op, "unavailable");
        }
    }

    fn fail(&mut self, op: Op, code: &str) -> Vec<Read> {
        self.busy = None;
        let stale = code == WORKSPACE_CONFIG_CHANGED;
        self.failure = Some(Failed { op, message: workspace_words(Some(op), code), stale });
        match (stale, self.selected.as_deref()) {
            (true, Some(id)) => Self::reads_of(id),
            _ => Vec::new(),
        }
    }

    fn replace(&mut self, detail: WorkspaceDetail) -> Vec<Read> {
        let id = detail.id.clone();
        self.detail = Some(detail);
        self.detail_error = None;
        self.generation += 1;
        self.busy = None;
        self.failure = None;
        vec![Read::Effective(id), Read::List]
    }

    /// The answer to a save. Returns whether the text was stored and the reads to send. Issues the host found
    /// are shown as issues, not as a failure; nothing was stored then.
    pub fn finish_save(&mut self, id: &str, result: Result<SaveOutcome, RpcFailure>) -> (bool, Vec<Read>) {
        if self.busy != Some(Op::Save) || self.selected.as_deref() != Some(id) {
            return (false, Vec::new());
        }
        match result {
            Ok(SaveOutcome::Saved(detail)) => {
                self.issues = Some(Vec::new());
                (true, self.replace(*detail))
            }
            Ok(SaveOutcome::Invalid(issues)) => {
                self.busy = None;
                self.issues = Some(issues);
                (false, Vec::new())
            }
            Err(failure) => (false, self.fail(Op::Save, &failure.code)),
        }
    }

    /// The answer to a confirm or reject: the workspace as it stands, on success.
    pub fn finish_decide(&mut self, id: &str, decision: Decision, result: Result<Box<WorkspaceDetail>, RpcFailure>) -> (bool, Vec<Read>) {
        let op = Op::from(decision);
        if self.busy != Some(op) || self.selected.as_deref() != Some(id) {
            return (false, Vec::new());
        }
        match result {
            Ok(detail) => {
                self.issues = None;
                (true, self.replace(*detail))
            }
            Err(failure) => (false, self.fail(op, &failure.code)),
        }
    }

    pub fn clear_failure(&mut self) {
        self.failure = None;
    }

    /// The link is Connected again: what the old connection knew is read again, and a write that was in
    /// flight has an answer that will not come.
    pub fn reconnected(&mut self) -> Vec<Read> {
        self.busy = None;
        self.validating = false;
        let mut reads = vec![Read::List];
        if let Some(id) = self.selected.as_deref() {
            reads.extend(Self::reads_of(id));
        }
        reads
    }
}

#[cfg(test)]
#[path = "workspace_config_model_tests.rs"]
mod tests;
