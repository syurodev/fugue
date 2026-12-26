//! Whether a call of a session may run: the policy of its approval mode and, where it asks, the
//! card a client answers. The card of a write shows what is written; the approval is bound to the
//! digest of the arguments, so nothing else can be written on it.
//!
//! A grant "for this session" covers every memory write (add, update, invalidate) of this run of
//! the session in its workspace, until the run ends, the vault locks, the host stops or the policy
//! of the workspace changes.

use std::fmt::Write as _;
use std::time::Duration;

use fugue_interaction::{decide, native_operation_key, ApprovalMode, Binding, Call, Kind, Outcome, Spec, Verdict};
use fugue_memory::{Entry, ToolName, ToolPlan};
use fugue_platform::errcode::{self, Code};
use fugue_platform::ids::IdGenerator;
use fugue_proto::generated::fugue::sessiontools::v1 as pb;
use fugue_rpc::RpcResult;
use fugue_vendorstore::Session as Record;
use serde::ser::{Serialize, SerializeMap, Serializer};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use super::memory::answer;
use super::rpc::{denied, ended, refused, SessionTools};
use super::tokens::SessionBinding;
use crate::errors::rpc_error;
use crate::services::interaction::Answer;
use crate::services::vendor::released_through;

/// How long a card waits for its answer. The Go host's waits for ever.
pub(crate) const CARD_LIFETIME: Duration = Duration::from_secs(30 * 60);

/// The arguments the store takes for `op`, in the order a card shows them. It ignores the others,
/// which the card therefore leaves out: what it shows is what gets written.
fn written_by(op: &str) -> &'static [&'static str] {
    match op {
        "add" => &["kind", "label", "summary", "keywords", "anchors", "body"],
        "update" => &["id", "revision", "kind", "label", "summary", "keywords", "anchors", "body"],
        _ => &["id", "revision", "reason", "superseded_by"],
    }
}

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

/// The entry an update or invalidation changes, masked.
struct Current {
    kind: &'static str,
    label: String,
    summary: String,
}

impl Serialize for Current {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(3))?;
        map.serialize_entry("kind", self.kind)?;
        map.serialize_entry("label", &self.label)?;
        map.serialize_entry("summary", &self.summary)?;
        map.end()
    }
}

/// What the card shows of a write. A field given as `null` is one left out.
struct Shown<'a> {
    fields: &'a Map<String, Value>,
    current: Option<Current>,
}

impl Serialize for Shown<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(None)?;
        let given = |name: &str| self.fields.get(name).filter(|value| !value.is_null());
        if let Some(op) = given("op") {
            map.serialize_entry("op", op)?;
        }
        if let Some(current) = &self.current {
            map.serialize_entry("current", current)?;
        }
        for name in written_by(given("op").and_then(Value::as_str).unwrap_or_default()) {
            if let Some(value) = given(name) {
                map.serialize_entry(name, value)?;
            }
        }
        map.end()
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

/// One call, as the policy and the card see it.
pub(super) struct Asked<'a> {
    pub(super) binding: &'a SessionBinding,
    pub(super) record: &'a Record,
    pub(super) tool: ToolName,
    pub(super) plan: Option<ToolPlan>,
    pub(super) arguments: &'a Arguments,
}

impl SessionTools {
    /// `None` when the call may run; else what the model reads instead. It may wait for a long
    /// time: the caller asks again afterwards whether the session may still call at all.
    pub(super) async fn gate(&self, asked: Asked<'_>) -> RpcResult<Option<pb::CallToolResponse>> {
        let Asked { binding, record, tool, plan, arguments } = asked;
        let mut call: Call = plan.as_ref().map(|plan| plan.call.clone()).unwrap_or_default();
        if !call.grant_scope_key.is_empty() {
            call.grant_scope_key = binding.scoped(&call.grant_scope_key);
        }
        let invocation = self.ids.new_id().map_err(|_| denied(Code::Internal, "allocate a tool invocation identity"))?;
        let check = Binding {
            session_id: binding.session_id.clone(),
            workspace_id: record.workspace_id.clone(),
            invocation_id: invocation.clone(),
            attempt_id: invocation,
            check_generation: 1,
            tool_name: tool.as_str().to_owned(),
            grant_scope_key: call.grant_scope_key.clone(),
            args_digest: digest(&arguments.text),
            ..Binding::default()
        };
        let verdict = decide(mode_of(&record.approval_mode), tool.tool().descriptor, &call, None, |_| self.approvals.granted(&check))
            .map_err(|_| denied(Code::Internal, "the tool policy could not be evaluated"))?;
        // Only a write is ever refused or asked about.
        let Some(plan) = plan else {
            return match verdict {
                Verdict::Run => Ok(None),
                _ => Err(denied(Code::Internal, "the tool policy could not be evaluated")),
            };
        };
        if verdict == Verdict::RefusePlanMode {
            return Ok(Some(stopped("refused by the session policy: plan_mode")));
        }
        // Neither the card nor the store holds a value the vault protects.
        if self.holds_protected(&arguments.fields).await? {
            return Ok(Some(stopped("the memory entry holds a protected value")));
        }
        let Verdict::Ask { offers, .. } = verdict else { return Ok(None) };
        self.ask(binding, check, plan, offers, arguments).await
    }

    async fn ask(
        &self,
        binding: &SessionBinding,
        check: Binding,
        plan: ToolPlan,
        offers: Vec<Outcome>,
        arguments: &Arguments,
    ) -> RpcResult<Option<pb::CallToolResponse>> {
        let current = match arguments.text_of("op") {
            "update" | "invalidate" => match self.current(&check.workspace_id, arguments).await? {
                Ok(current) => Some(current),
                Err(refusal) => return Ok(Some(refusal)),
            },
            _ => None,
        };
        let detail = serde_json::to_string_pretty(&Shown { fields: &arguments.fields, current })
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
        // Watched from before the card exists, so that no end of the token is missed.
        let mut revoked = self.vendors.tokens().revocation(binding).ok_or_else(ended)?;
        let answer = tokio::select! {
            biased;
            answer = self.approvals.confirm(spec, CARD_LIFETIME) => answer.map_err(|err| rpc_error(&err))?,
            _ = revoked.changed() => return Err(ended()),
        };
        // The entry is checked by the store, which writes only over the revision the card showed.
        match answer {
            Answer::Allowed => Ok(None),
            Answer::Denied => Ok(Some(stopped("the user did not allow this call"))),
            Answer::Expired => Ok(Some(stopped("the approval expired before the user answered"))),
            Answer::Unusable => Err(denied(Code::FailedPrecondition, "the approval could not be used for this call")),
        }
    }

    /// The entry a write names, when it is at the revision the write expects; else what the model
    /// reads, with no card shown.
    async fn current(&self, workspace_id: &str, arguments: &Arguments) -> RpcResult<Result<Current, pb::CallToolResponse>> {
        let entry: Entry = match self.memory.get(workspace_id, arguments.text_of("id")).await {
            Ok(entry) => entry,
            Err(failure) => return Ok(Err(stopped(&errcode::expose(&failure.error).1))),
        };
        if arguments.fields.get("revision").and_then(Value::as_u64) != Some(entry.revision) {
            return Ok(Err(stopped("memory entry revision conflict")));
        }
        Ok(Ok(Current {
            kind: entry.kind.as_str(),
            label: self.released(&entry.label).await?,
            summary: self.released(&entry.summary).await?,
        }))
    }

    /// Whether a text of the arguments holds a value that may not leave the host.
    async fn holds_protected(&self, fields: &Map<String, Value>) -> RpcResult<bool> {
        for text in texts(fields.values()) {
            if !text.is_empty() && self.released(text).await? != *text {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// `text` masked, or a refusal when the protected values of this unlock are not known.
    pub(super) async fn released(&self, text: &str) -> RpcResult<String> {
        let masked = released_through(&self.vault, self.transcripts.mask().as_ref(), text).await;
        if masked.is_empty() && !text.is_empty() {
            self.unlocked()?;
            return Err(refused(&errcode::Error::new(Code::Unavailable, "the result could not be released")));
        }
        Ok(masked)
    }
}

/// Every string inside `values`.
fn texts<'a>(values: impl Iterator<Item = &'a Value>) -> Vec<&'a String> {
    let mut found = Vec::new();
    let mut waiting: Vec<&Value> = values.collect();
    while let Some(value) = waiting.pop() {
        match value {
            Value::String(text) => found.push(text),
            Value::Array(items) => waiting.extend(items),
            Value::Object(fields) => waiting.extend(fields.values()),
            Value::Null | Value::Bool(_) | Value::Number(_) => {}
        }
    }
    found
}

#[cfg(test)]
#[path = "tests/confirm.rs"]
mod tests;
