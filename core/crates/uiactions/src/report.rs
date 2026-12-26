//! What goes in and out of the service: the ports, the requests it publishes, what it answers
//! and what it records.

use std::collections::BTreeMap;
use std::time::{Duration, SystemTime};

use fugue_platform::errcode::Error;

use crate::registry::FieldType;

/// What the host knows of a session. The label is derived by the host, never sent by the agent.
#[derive(Clone)]
pub struct SessionInfo {
    pub workspace_id: String,
    pub label: String,
}

/// The ports of a [`Service`]. Their calls may block.
pub trait Ports: Send + Sync {
    /// The session a request comes from. The caller has already authenticated it.
    fn session(&self, session_id: &str) -> Result<SessionInfo, Error>;
    /// Hands a request to the workspace's windows and says how many took it.
    fn publish(&self, workspace_id: &str, request: &Request) -> Result<usize, Error>;
    /// Records one request: names, never a value and never a path.
    fn audit(&self, entry: AuditEntry);
    /// Whether the text holds a known secret. A failure refuses the draft.
    fn holds_secret(&self, text: &str) -> Result<bool, Error>;
    fn vault_locked(&self) -> bool;
}

/// Whether a request opens a screen or fills one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Open,
    Prefill,
}

impl Kind {
    /// The wire value.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Prefill => "prefill",
        }
    }
}

/// The stable code of a refused request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Code {
    UnknownScreen,
    UnknownField,
    SecretField,
    InvalidValue,
    TooLarge,
    ItemNotVisible,
    RateLimited,
    VaultLocked,
}

impl Code {
    /// The wire value.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::UnknownScreen => "unknown_screen",
            Self::UnknownField => "unknown_field",
            Self::SecretField => "secret_field",
            Self::InvalidValue => "invalid_value",
            Self::TooLarge => "too_large",
            Self::ItemNotVisible => "item_not_visible",
            Self::RateLimited => "rate_limited",
            Self::VaultLocked => "vault_locked",
        }
    }
}

/// Why a request was not delivered.
#[derive(Debug)]
pub enum Refusal {
    /// Refused by a rule. `field` is a registered name or empty.
    Rule {
        code: Code,
        field: String,
        retry_after: Duration,
    },
    Failed(Error),
}

pub(crate) fn refused(code: Code) -> Refusal {
    Refusal::Rule { code, field: String::new(), retry_after: Duration::ZERO }
}

pub(crate) fn refused_field(code: Code, field: &str) -> Refusal {
    Refusal::Rule { code, field: field.to_string(), retry_after: Duration::ZERO }
}

/// The outcome of a request that was not refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Delivered,
    NoWindow,
    Declined,
}

impl Status {
    /// The wire value.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Delivered => "delivered",
            Self::NoWindow => "no_window",
            Self::Declined => "declined",
        }
    }
}

/// What the agent is told. `request_id` is set for a delivered one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reply {
    pub status: Status,
    pub request_id: String,
}

/// What a window receives. It treats every value as untrusted and saves nothing by itself.
pub struct Request {
    pub kind: Kind,
    pub screen: String,
    pub item_id: String,
    pub draft: BTreeMap<String, String>,
    pub session_id: String,
    pub session_label: String,
    pub request_id: String,
    pub expires_at: SystemTime,
}

/// What the audit records of one request.
#[derive(Debug)]
pub struct AuditEntry {
    pub session_id: String,
    pub workspace_id: String,
    /// Empty for a screen that is not registered: an agent writes no text into the audit.
    pub screen: String,
    pub kind: Kind,
    pub fields: Vec<String>,
    pub result: &'static str,
    pub at: SystemTime,
}

/// One prefillable field, as the agent sees it.
pub struct FieldView {
    pub name: String,
    pub kind: FieldType,
    pub max_bytes: usize,
    pub values: Vec<String>,
}

/// One screen, as the agent sees it.
pub struct ScreenView {
    pub id: String,
    pub title: String,
    pub item_kind: String,
    pub fields: Vec<FieldView>,
}
