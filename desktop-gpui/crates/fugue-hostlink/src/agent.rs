//! What an agent asks the app to show (FUG-514), typed, after the arrival check of `agent_wire.rs`.
//!
//! Every string here is untrusted: it is drawn as plain text, never logged, and `Debug` prints ids and counts only. No
//! secret value arrives: a field that names one carries the name.

use std::collections::BTreeMap;

use super::agent_link::VaultEpoch;
use super::redacted::redacted_debug;

/// Whether the screen may read its data as soon as it opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentLoad {
    Auto,
    /// Read nothing until the user clicks.
    OnClick,
}

/// Which control shows a value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentFieldKind {
    Text,
    HostName,
    Int,
    Enum,
    Bool,
    Path,
    Ref,
    Multiline,
    List,
    /// The name of a stored secret, never its value.
    SecretRef,
}

/// What a field decides, so that a stored secret is guarded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentFieldRole {
    None,
    /// Where a stored secret is sent, or as whom.
    Endpoint,
    /// What is trusted there.
    TrustAnchor,
}

/// Whether the action, with this content, changes anything.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentEffect {
    Read,
    Change,
}

/// One field the agent filled.
#[derive(Clone, PartialEq, Eq)]
pub struct AgentField {
    pub name: String,
    pub label: String,
    pub kind: AgentFieldKind,
    pub role: AgentFieldRole,
    /// How to colour a multiline value; empty for none.
    pub syntax: String,
    pub value: AgentValue,
}

#[derive(Clone, PartialEq, Eq)]
pub enum AgentValue {
    /// Every kind but a list: a number in decimal, `true` or `false`.
    Text(String),
    /// The entries of a list, each with its filled attributes.
    List(Vec<Vec<AgentField>>),
}

/// What the user is asked to start. Only the user starts it.
#[derive(Clone, PartialEq, Eq)]
pub struct AgentAction {
    pub id: String,
    pub label: String,
    pub effect: AgentEffect,
    /// What the agent will learn, shown before the user starts: when nothing was changed, and when the user changed
    /// something.
    pub tells: String,
    pub tells_when_edited: String,
}

/// One request: show this screen, and for a draft, fill it. The app saves, deletes and runs nothing by itself.
#[derive(Clone, PartialEq, Eq)]
pub struct AgentRequest {
    /// With an action, the id of the request the user is asked to start.
    pub request_id: String,
    /// The workspace the request is for.
    pub workspace_id: String,
    pub session_id: String,
    /// Made by the host: who asks, to show to the user.
    pub session_label: String,
    pub screen: String,
    pub title: String,
    /// Which item, by the screen's keys; empty for a new form or a screen without items.
    pub target: BTreeMap<String, String>,
    pub view: Option<String>,
    pub load: AgentLoad,
    /// The session opened this screen and target itself. When false, a saved item is filled only after a yes.
    pub opened_by_session: bool,
    /// Milliseconds since the Unix epoch: past it the request is dropped.
    pub expires_at_ms: i64,
    /// Empty for an open.
    pub draft: Vec<AgentField>,
    pub action: Option<AgentAction>,
    /// A result the host keeps for the session, to be shown on the screen.
    pub result_id: Option<String>,
    /// The state of the vault the host made the request in; an empty incarnation from a host that says none.
    pub vault: VaultEpoch,
}

redacted_debug!(AgentRequest, "AgentRequest", request_id, load, opened_by_session);
redacted_debug!(AgentField, "AgentField", kind, role);
redacted_debug!(AgentAction, "AgentAction", effect);

impl std::fmt::Debug for AgentValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Text(_) => f.write_str("Text(..)"),
            Self::List(entries) => write!(f, "List({})", entries.len()),
        }
    }
}
