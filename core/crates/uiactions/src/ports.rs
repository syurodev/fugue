//! What the host does for the service, and what goes to the app and to the audit.

use std::time::SystemTime;

use fugue_platform::errcode::Error;

use crate::module::{Answer, Load};
use crate::screen::Field;
use crate::value::{Target, Value};

/// What the host knows of a session. The host makes the label; an agent never sends it.
#[derive(Clone)]
pub struct SessionInfo {
    pub workspace_id: String,
    pub label: String,
}

/// The ports of a [`crate::Service`].
pub trait Ports: Send + Sync {
    /// The session a request comes from. The caller has already authenticated it.
    fn session<'a>(&'a self, session_id: &'a str) -> Answer<'a, Result<SessionInfo, Error>>;
    /// Whether the text holds a known secret. An error refuses the draft: nothing passes unchecked.
    fn holds_secret<'a>(&'a self, text: &'a str) -> Answer<'a, Result<bool, Error>>;
    /// Whether a stored secret of this name is seen from the workspace.
    fn secret_visible<'a>(&'a self, workspace_id: &'a str, name: &'a str) -> Answer<'a, Result<bool, Error>>;
    /// A mark of the present unlock; `None` while the vault is locked.
    fn unlock_mark(&self) -> Option<u64>;
    /// The run of the session that holds now, another after each end and start; `None` for one that
    /// ended. It is asked under the lock of the result store, so it must not call into the service.
    fn session_run(&self, session_id: &str) -> Option<u64>;
    /// Hands the event to the newest window of the workspace. With a `mark` (the event carries a
    /// draft or names a result) only while that unlock still holds.
    fn publish(&self, workspace_id: &str, event: UiEvent, mark: Option<u64>) -> Delivery;
    /// Records one request.
    fn audit(&self, entry: AuditEntry);
}

/// What became of an event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delivery {
    Delivered,
    /// No window watches the workspace. Nothing is kept for one that comes later.
    NoWindow,
    /// The window cannot draw the screen.
    NotSupported,
    /// The vault locked: the draft was dropped.
    Locked,
}

/// What a window gets. It treats every value as untrusted and saves nothing by itself.
pub struct UiEvent {
    pub request_id: String,
    /// The result the screen shows, for the module's own call; empty for none. With one, the app
    /// reads that result and nothing else by itself.
    pub result_id: String,
    pub session_id: String,
    pub session_label: String,
    pub screen: &'static str,
    pub title: &'static str,
    /// Empty for a new form, or a screen without items.
    pub target: Target,
    pub view: Option<&'static str>,
    pub load: Load,
    /// This session opened this screen and target itself; else the app asks the user before it
    /// fills a saved item.
    pub opened_by_session: bool,
    pub expires_at: SystemTime,
    /// Empty for an open.
    pub draft: Vec<Filled>,
}

/// One filled field with what the app needs to show it, so the app keeps no copy of the registry.
pub struct Filled {
    pub field: Field,
    pub value: Value,
}

/// What was asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verb {
    Open,
    Prefill,
}

impl Verb {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Prefill => "prefill",
        }
    }
}

/// What the audit records of one request. Every name is a registered one: a `'static` name cannot
/// carry text of the agent.
#[derive(Debug)]
pub struct AuditEntry {
    pub session_id: String,
    pub workspace_id: String,
    /// Empty for a screen that is not registered.
    pub screen: &'static str,
    pub verb: Verb,
    pub fields: Vec<&'static str>,
    pub result: &'static str,
}
