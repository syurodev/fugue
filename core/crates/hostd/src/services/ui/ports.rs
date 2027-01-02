//! What the host does for the layer.

use std::sync::{Arc, Weak};

use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::IdGenerator;
use fugue_secretstore::{Caller, SecretService};
use fugue_uiactions::{ActionAudit, Answer, Ask, AuditEntry, Delivery, Effect, End, Ports, SessionInfo, UiEvent, WAIT_LIFETIME};
use fugue_vault::{State, Vault};

use super::watchers::Watchers;
use super::{end_of, wire};
use crate::config::LogLevel;
use crate::log::HostLogger;
use crate::services::interaction::{Action, Approvals};
use crate::services::sessiontools::SessionTokens;
use crate::services::transcript::Transcripts;
use crate::services::vendor::released_through;

pub(super) struct HostPorts {
    pub(super) transcripts: Arc<Transcripts>,
    pub(super) stored: Arc<SecretService>,
    pub(super) vault: Vault,
    pub(super) watchers: Arc<Watchers>,
    pub(super) logger: Arc<HostLogger>,
    /// Weak: the tokens hold the screen tools, which hold these ports.
    pub(super) tokens: Weak<SessionTokens>,
    /// Owns the entry of a request while it waits.
    pub(super) approvals: Arc<Approvals>,
    pub(super) ids: Arc<dyn IdGenerator>,
}

/// The vendor's name and the end of the id, as the Go host labels a session.
fn label(vendor: &str, id: &str) -> String {
    let from = id.char_indices().rev().nth(3).map_or(0, |(at, _)| at);
    format!("{vendor} #{}", &id[from..])
}

impl Ports for HostPorts {
    fn session<'a>(&'a self, session_id: &'a str) -> Answer<'a, Result<SessionInfo, Error>> {
        Box::pin(async move {
            let record = self.transcripts.records().snapshot(session_id).await?;
            if record.workspace_id.is_empty() {
                return Err(Error::new(Code::FailedPrecondition, "the session is bound to no workspace"));
            }
            Ok(SessionInfo { label: label(&record.vendor, &record.id), workspace_id: record.workspace_id })
        })
    }

    /// A text the mask of the transcripts changes holds a secret.
    fn holds_secret<'a>(&'a self, text: &'a str) -> Answer<'a, Result<bool, Error>> {
        Box::pin(async move {
            let mask = self.transcripts.mask();
            // Until the values of this unlock are read, nothing is let through.
            mask.ready().await?;
            let changed = mask.redact(text).as_ref() != text;
            Ok(changed)
        })
    }

    fn secret_visible<'a>(&'a self, workspace_id: &'a str, name: &'a str) -> Answer<'a, Result<bool, Error>> {
        Box::pin(async move {
            // The host asks for itself: the agent learns only whether a name it gave is seen.
            let stored = self.stored.list(Caller::App, None).await?;
            let seen = |kind: &str, id: &str| kind == "global" || (kind == "workspace" && id == workspace_id);
            Ok(stored.iter().any(|meta| meta.name == name && seen(&meta.scope.kind, &meta.scope.id)))
        })
    }

    fn unlock_mark(&self) -> Option<u64> {
        let snapshot = self.vault.snapshot();
        (snapshot.state == State::Unlocked).then_some(snapshot.revision)
    }

    /// The run of the working token, which is taken back before the runtime says that its session
    /// ended.
    fn session_run(&self, session_id: &str) -> Option<u64> {
        self.tokens.upgrade()?.run_of(session_id)
    }

    fn stops(&self, session_id: &str) -> u64 {
        self.approvals.stops(session_id)
    }

    fn publish(&self, workspace_id: &str, event: UiEvent, mark: Option<u64>) -> Delivery {
        let screen = event.screen;
        // Taken before the event is queued: a lock from here on leaves it with a state that has
        // passed, and the app drops it.
        let now = self.vault.snapshot();
        let message = wire::event(event, &now);
        let Some(mark) = mark else { return self.watchers.offer(workspace_id, screen, message) };
        if now.revision != mark {
            return Delivery::Locked;
        }
        // A lock waits for this, so it cannot fall between the check and the queue it empties. No
        // test holds this line alone: one would have to lock between these two steps.
        let offered = self.vault.with_unlocked(&now, || Ok(self.watchers.offer(workspace_id, screen, message)));
        offered.unwrap_or(Delivery::Locked)
    }

    /// One line of names: no value, target or label of a request.
    fn audit(&self, entry: AuditEntry) {
        let AuditEntry { session_id, workspace_id, screen, verb, fields, result } = entry;
        let line = format!(
            "ui request: audit=uiactions session={session_id} workspace={workspace_id} screen={screen} verb={} fields={} result={result}",
            verb.as_str(),
            fields.join(",")
        );
        self.logger.log(LogLevel::Info, &line);
    }

    fn ask(&self, ask: Ask<'_>) -> Result<String, Error> {
        let Ask { session_id, workspace_id, label, body, effect } = ask;
        let id = self.ids.new_id().map_err(|err| Error::wrap(Code::Internal, "allocate a request id", err))?;
        let changes = effect == Effect::Change;
        self.approvals.ask_action(id, Action { session_id, workspace_id, label, body, changes, lifetime: WAIT_LIFETIME })
    }

    fn claim(&self, request_id: &str) -> Result<(), Error> {
        self.approvals.claim_action(request_id)
    }

    fn retract(&self, session_id: &str) {
        self.approvals.retract_action(session_id);
    }

    fn ending(&self, request_id: &str) -> Option<End> {
        self.approvals.action_outcome(request_id).and_then(end_of)
    }

    fn planning<'a>(&'a self, session_id: &'a str) -> Answer<'a, Result<bool, Error>> {
        Box::pin(async move { Ok(self.transcripts.records().snapshot(session_id).await?.approval_mode == "plan") })
    }

    fn mask<'a>(&'a self, text: &'a str) -> Answer<'a, Result<String, Error>> {
        Box::pin(async move {
            let masked = released_through(&self.vault, self.transcripts.mask().as_ref(), text).await;
            if masked.is_empty() && !text.is_empty() {
                return Err(Error::new(Code::Unavailable, "the text could not be released"));
            }
            Ok(masked)
        })
    }

    /// One line of names and codes.
    fn audit_action(&self, entry: ActionAudit) {
        let ActionAudit { session_id, workspace_id, action, stage, result } = entry;
        let line = format!(
            "ui action: audit=uiactions session={session_id} workspace={workspace_id} action={action} stage={stage} result={result}"
        );
        self.logger.log(LogLevel::Info, &line);
    }
}
