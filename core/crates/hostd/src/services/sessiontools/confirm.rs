//! Whether a call of a session may run: the policy of its approval mode and, where it asks, the
//! card a client answers. The card of a write shows what is written; the approval is bound to the
//! digest of the arguments, so nothing else can be written on it. What let a write run is asked
//! again on the database thread, right before the write is committed.
//!
//! A grant "for this session" covers every memory write (add, update, invalidate, of verified
//! entries too) of this run of the session in its workspace, until the run ends, the vault locks,
//! the host stops or the policy of the workspace changes. The revision of that policy is part of
//! the grant: a card that was put up as the policy changed grants nothing under the new one.

use std::fmt::Write as _;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use fugue_interaction::{decide, native_operation_key, ApprovalMode, Binding, Call, Kind, Outcome, Spec, Verdict};
use fugue_memory::{AgentSession, CommitGate, ToolName, ToolPlan};
use fugue_platform::errcode::{self, Code};
use fugue_platform::ids::IdGenerator;
use fugue_proto::generated::fugue::sessiontools::v1 as pb;
use fugue_rpc::{RpcError, RpcResult};
use fugue_vendorstore::Session as Record;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use super::memory::answer;
use super::rpc::{denied, ended, refused, SessionTools};
use super::run::RunLimits;
use super::shown::{texts, Current, Shown};
use super::tokens::SessionBinding;
use crate::config::LogLevel;
use crate::errors::rpc_error;
use crate::services::interaction::Answer;
use crate::services::vendor::released_through;

/// How long a card waits for its answer. The Go host's waits for ever.
pub(crate) const CARD_LIFETIME: Duration = Duration::from_secs(30 * 60);
/// The most of the user's words about a denial that the model reads.
const NOTE_MAX_BYTES: usize = 1024;

const PLAN_REFUSAL: &str = "refused by the session policy: plan_mode";
const NOT_ALLOWED: &str = "the user did not allow this call";

/// The arguments of a call: the text as sent and what it holds.
pub(super) struct Arguments {
    pub(super) text: String,
    pub(super) fields: Map<String, Value>,
}

impl Arguments {
    fn text_of(&self, name: &str) -> &str {
        self.fields.get(name).and_then(Value::as_str).unwrap_or_default()
    }
}

/// What a call that may not run answers: a result the model reads.
pub(super) fn stopped(text: &str) -> pb::CallToolResponse {
    answer(text.to_owned(), true)
}

fn mode_of(word: &str) -> ApprovalMode {
    match word {
        "plan" => ApprovalMode::Plan,
        "auto" => ApprovalMode::Auto,
        "full" => ApprovalMode::Full,
        // An unknown mode, and none, ask.
        _ => ApprovalMode::Ask,
    }
}

fn digest(text: &str) -> String {
    let mut hex = String::with_capacity(64);
    for byte in Sha256::digest(text.as_bytes()) {
        // Writing into a `String` cannot fail.
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

/// The scope of a grant under the policy of `revision`.
fn under(scope: &str, revision: Option<i64>) -> String {
    match (scope.is_empty(), revision) {
        (true, _) => String::new(),
        (false, Some(revision)) => format!("{scope}@{revision}"),
        (false, None) => scope.to_owned(),
    }
}

/// One call, as the policy and the card see it.
pub(super) struct Asked {
    pub(super) binding: SessionBinding,
    /// Read once: the policy, the card and the call see one session.
    pub(super) record: Record,
    pub(super) tool: ToolName,
    pub(super) plan: Option<ToolPlan>,
    pub(super) arguments: Arguments,
    pub(super) limits: Arc<RunLimits>,
}

impl Asked {
    /// The session as memory knows it, from `record`.
    pub(super) fn session(&self, record: &Record) -> AgentSession {
        AgentSession { id: record.id.clone(), role: record.role.clone(), workspace_id: record.workspace_id.clone() }
    }

    /// What the policy looks at; a grant is one of this run alone.
    fn call(&self) -> Call {
        let mut call: Call = self.plan.as_ref().map(|plan| plan.call.clone()).unwrap_or_default();
        if !call.grant_scope_key.is_empty() {
            call.grant_scope_key = self.binding.scoped(&call.grant_scope_key);
        }
        call
    }

    /// What `mode` makes of this call, `approved` or not.
    fn verdict(&self, mode: &str, approved: bool) -> Result<Verdict, errcode::Error> {
        decide(mode_of(mode), self.tool.tool().descriptor, &self.call(), None, |_| approved)
            .map_err(|_| errcode::Error::new(Code::Internal, "the tool policy could not be evaluated"))
    }
}

fn unreadable(_: fugue_workspace::Error) -> errcode::Error {
    errcode::Error::new(Code::Internal, "the workspace configuration could not be read")
}

/// Whether the policy lets the call run without asking anybody.
fn runs(verdict: &Verdict) -> bool {
    matches!(verdict, Verdict::Run | Verdict::RunGranted)
}

/// What let a write run, which is asked again before it is committed.
pub(super) enum Approval {
    /// The approval mode alone.
    Mode,
    /// A grant for the session, and the revision of the workspace's policy it is one of.
    Grant(Box<Binding>, Option<i64>),
    /// The answer of its card, and the revision of the workspace's policy when it was
    /// shown.
    Card(Option<i64>),
}

/// What a call needs before its tool runs.
pub(super) enum Judged {
    /// It does not run: the model reads this.
    Instead(pb::CallToolResponse),
    Run(Approval),
    /// The card, and the revision of the workspace's policy it is shown under.
    Ask(Box<Spec>, Option<i64>),
}

impl SessionTools {
    /// Whether the call runs, is refused or needs a card. It waits for nobody.
    pub(super) async fn judge(&self, asked: &Asked) -> RpcResult<Judged> {
        let Some(plan) = &asked.plan else {
            // Only a write is ever refused or asked about.
            return match asked.verdict(&asked.record.approval_mode, false).map_err(|err| refused(&err))? {
                Verdict::Run => Ok(Judged::Run(Approval::Mode)),
                _ => Err(denied(Code::Internal, "the tool policy could not be evaluated")),
            };
        };
        if let Some(closed) = asked.limits.writes_closed() {
            return Ok(Judged::Instead(stopped(closed)));
        }
        // Read once, before the grant is looked up: the card and its grant are of this policy.
        let revision = self.policy_revision(&asked.record.workspace_id).await?;
        let invocation = self.ids.new_id().map_err(|_| denied(Code::Internal, "allocate a tool invocation identity"))?;
        let check = Binding {
            session_id: asked.binding.session_id.clone(),
            workspace_id: asked.record.workspace_id.clone(),
            invocation_id: invocation.clone(),
            attempt_id: invocation,
            check_generation: 1,
            tool_name: asked.tool.as_str().to_owned(),
            grant_scope_key: under(&asked.call().grant_scope_key, revision),
            args_digest: digest(&asked.arguments.text),
            ..Binding::default()
        };
        let granted = self.approvals.granted(&check);
        let verdict = asked.verdict(&asked.record.approval_mode, granted).map_err(|err| refused(&err))?;
        if verdict == Verdict::RefusePlanMode {
            return Ok(Judged::Instead(stopped(PLAN_REFUSAL)));
        }
        // What the store would refuse is refused before anything else looks at the values.
        if let Err(failure) = self.tools.preflight(&asked.session(&asked.record), &asked.arguments.text).await {
            // But that a label is taken would tell, for free, that a protected one was guessed.
            if failure.error.code() == Code::MemoryLabelTaken {
                if let Some(refusal) = self.protected_refusal(asked).await? {
                    return Ok(Judged::Instead(refusal));
                }
            }
            let text = errcode::expose(&failure.error).1;
            return Ok(Judged::Instead(stopped(&self.released(&text).await?)));
        }
        if let Some(refusal) = self.protected_refusal(asked).await? {
            return Ok(Judged::Instead(refusal));
        }
        let offers = match verdict {
            Verdict::Ask { offers, .. } => offers,
            Verdict::RunGranted => return Ok(Judged::Run(Approval::Grant(Box::new(check), revision))),
            _ => return Ok(Judged::Run(Approval::Mode)),
        };
        self.card(asked, check, plan, offers, revision).await
    }

    /// The card of a write.
    async fn card(&self, asked: &Asked, check: Binding, plan: &ToolPlan, offers: Vec<Outcome>, revision: Option<i64>) -> RpcResult<Judged> {
        let current = match asked.arguments.text_of("op") {
            "update" | "invalidate" => match self.current(&check.workspace_id, &asked.arguments).await? {
                Ok(current) => Some(current),
                Err(refusal) => return Ok(Judged::Instead(refusal)),
            },
            _ => None,
        };
        let detail = serde_json::to_string_pretty(&Shown { fields: &asked.arguments.fields, current })
            .map_err(|_| denied(Code::Internal, "write the tool confirmation"))?;
        let operation = native_operation_key(&check.invocation_id, &check.attempt_id, check.check_generation)
            .map_err(|_| denied(Code::Internal, "key the tool confirmation"))?;
        let label = if offers.contains(&Outcome::AllowedSession) { plan.grant_scope_label } else { "" };
        let spec = Spec {
            operation_id: operation,
            kind: Kind::Confirm,
            summary: plan.summary.to_owned(),
            detail,
            // The word of the tool's own risk: every call that asks is a write.
            risk: "write".to_owned(),
            grant_scope_label: label.to_owned(),
            offers,
            binding: check,
            ..Spec::default()
        };
        Ok(Judged::Ask(Box::new(spec), revision))
    }

    async fn policy_revision(&self, workspace_id: &str) -> RpcResult<Option<i64>> {
        let workspace_id = workspace_id.to_owned();
        let read = self.store.call(move |conn| fugue_workspace::policy_revision(conn, &workspace_id).map_err(unreadable));
        read.await.map_err(|err| refused(&err))
    }

    /// Shows the card and waits for its end. `None` when the user allowed the call.
    pub(super) async fn wait(&self, asked: &Asked, spec: Spec) -> RpcResult<Option<pb::CallToolResponse>> {
        // Another call of the run may have closed its writes meanwhile.
        if let Some(closed) = asked.limits.writes_closed() {
            return Ok(Some(stopped(closed)));
        }
        // Watched from before the card exists, so that no end of the token is missed.
        let mut revoked = self.vendors.tokens().revocation(&asked.binding).ok_or_else(ended)?;
        let answer = tokio::select! {
            biased;
            answer = self.approvals.confirm(spec, CARD_LIFETIME) => answer.map_err(|err| rpc_error(&err))?,
            _ = revoked.changed() => return Err(ended()),
        };
        Ok(match answer {
            Answer::Allowed => {
                asked.limits.write_allowed();
                None
            }
            Answer::Denied(note) => {
                asked.limits.write_denied();
                Some(stopped(&self.denial(&note).await))
            }
            Answer::Withdrawn => Some(stopped("the approval was withdrawn before the user answered")),
            Answer::Expired => Some(stopped("the approval expired before the user answered")),
            Answer::Unusable => return Err(denied(Code::FailedPrecondition, "the approval could not be used for this call")),
        })
    }

    /// What the model reads of a denial: with the user's words, when they gave any that may leave
    /// the host.
    async fn denial(&self, note: &str) -> String {
        let note = released_through(&self.vault, self.transcripts.mask().as_ref(), note.trim()).await;
        let mut end = note.len().min(NOTE_MAX_BYTES);
        while !note.is_char_boundary(end) {
            end -= 1;
        }
        match note[..end].trim() {
            "" => NOT_ALLOWED.to_owned(),
            words => format!("{NOT_ALLOWED}. The user said: {words}"),
        }
    }

    /// Looks again after a card, whose answer may have been long in coming: the record of the
    /// session, its approval mode and the protected values.
    pub(super) async fn after_card(&self, asked: &Asked) -> RpcResult<Result<Record, pb::CallToolResponse>> {
        let record = self.record(&asked.binding).await?.ok_or_else(ended)?;
        if !runs(&asked.verdict(&record.approval_mode, true).map_err(|err| refused(&err))?) {
            return Ok(Err(stopped(PLAN_REFUSAL)));
        }
        Ok(match self.protected_refusal(asked).await? {
            Some(refusal) => Err(refusal),
            None => Ok(record),
        })
    }

    /// Neither the card nor the store gets a value the vault protects. That a value is refused
    /// tells that it was guessed: a refusal costs the session a write, and a few close them.
    async fn protected_refusal(&self, asked: &Asked) -> RpcResult<Option<pb::CallToolResponse>> {
        if !self.holds_protected(&asked.arguments.fields).await? {
            return Ok(None);
        }
        let session = &asked.binding.session_id;
        self.memory.charge_refusal(session);
        if asked.limits.protected_refused() {
            let line = format!("memory writes closed after writes with a protected value session_id={session}");
            self.logger.log(LogLevel::Warn, &line);
        }
        Ok(Some(stopped("the memory entry holds a protected value")))
    }

    /// Commits the write of `asked` only while what let it run still holds. `gone` is set once
    /// nobody waits for the call.
    pub(super) fn commit_gate(self: &Arc<Self>, asked: &Arc<Asked>, approval: Approval, gone: Arc<AtomicBool>) -> CommitGate {
        let (tools, asked) = (Arc::clone(self), Arc::clone(asked));
        // A lock since now, unlocked again or not, refuses the commit.
        let unlocked = self.vault.snapshot();
        Arc::new(move |tx| {
            let refuse = |code, message| errcode::Error::new(code, message);
            if gone.load(Ordering::SeqCst) {
                return Err(refuse(Code::Canceled, "the call was given up").into());
            }
            let binding = &asked.binding;
            // A run leaves the host only after its token ended: a live token stands for the run.
            if !tools.vendors.tokens().live(binding) {
                return Err(refuse(Code::PermissionDenied, "the session token is no longer valid").into());
            }
            let mode = fugue_vendorstore::approval_mode(&tx, &binding.session_id)?;
            let unchanged = |given: &Option<i64>| {
                let now = fugue_workspace::policy_revision(&tx, &asked.record.workspace_id).map_err(unreadable)?;
                Ok::<_, errcode::Error>(now == *given)
            };
            let approved = match &approval {
                Approval::Mode => false,
                Approval::Grant(check, given) => tools.approvals.granted(check) && unchanged(given)?,
                Approval::Card(shown) => unchanged(shown)?,
            };
            match asked.verdict(&mode, approved)? {
                verdict if runs(&verdict) => {}
                Verdict::RefusePlanMode => return Err(refuse(Code::PermissionDenied, PLAN_REFUSAL).into()),
                _ => return Err(refuse(Code::PermissionDenied, "the approval of this write no longer holds").into()),
            }
            let commit = || tx.commit().map_err(|_| errcode::Error::new(Code::Internal, "commit the workspace memory write"));
            Ok(tools.vault.with_unlocked(&unlocked, commit)?)
        })
    }

    /// The entry a write names, when it is at the revision the write expects; else what the model
    /// reads, with no card shown.
    async fn current(&self, workspace_id: &str, arguments: &Arguments) -> RpcResult<Result<Current, pb::CallToolResponse>> {
        let entry = match self.memory.get(workspace_id, arguments.text_of("id")).await {
            Ok(entry) => entry,
            Err(failure) => return Ok(Err(stopped(&errcode::expose(&failure.error).1))),
        };
        if arguments.fields.get("revision").and_then(Value::as_u64) != Some(entry.revision) {
            return Ok(Err(stopped("memory entry revision conflict")));
        }
        let mut current = Current::of(entry);
        for text in [&mut current.label, &mut current.summary, &mut current.body] {
            *text = self.released(text).await?;
        }
        let anchored = current.anchors.iter_mut().flat_map(|a| [&mut a.root_name, &mut a.rel_path]);
        for text in current.keywords.iter_mut().chain(anchored) {
            *text = self.released(text).await?;
        }
        Ok(Ok(current))
    }

    /// Whether a text of the arguments holds a value that may not leave the host.
    async fn holds_protected(&self, fields: &Map<String, Value>) -> RpcResult<bool> {
        for text in texts(fields.values()) {
            if !text.is_empty() && self.released(&text).await? != text {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// What a caller is told of a text that cannot be masked: that the vault locked, when it did.
    pub(super) fn unreleased(&self) -> RpcError {
        match self.unlocked() {
            Err(locked) => locked,
            Ok(()) => refused(&errcode::Error::new(Code::Unavailable, "the result could not be released")),
        }
    }

    /// `text` masked, or a refusal when the protected values of this unlock are not known.
    pub(super) async fn released(&self, text: &str) -> RpcResult<String> {
        let masked = released_through(&self.vault, self.transcripts.mask().as_ref(), text).await;
        if masked.is_empty() && !text.is_empty() {
            return Err(self.unreleased());
        }
        Ok(masked)
    }
}

#[cfg(test)]
#[path = "tests/confirm.rs"]
mod tests;
