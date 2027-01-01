//! What the host does for the service, and what goes to the app and to the audit.

use std::time::SystemTime;

use fugue_platform::errcode::Error;

use crate::action::{Action, Effect};
use crate::module::{Answer, Load};
use crate::requests::End;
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
    /// ended. It is asked under the lock of a store, so it must not call into the service.
    fn session_run(&self, session_id: &str) -> Option<u64>;
    /// The user's stops of the session so far. It is asked as [`Ports::session_run`] is.
    fn stops(&self, session_id: &str) -> u64;
    /// Hands the event to the newest window of the workspace. With a `mark` (the event carries a
    /// draft or names a result) only while that unlock still holds.
    fn publish(&self, workspace_id: &str, event: UiEvent, mark: Option<u64>) -> Delivery;
    /// Records one request.
    fn audit(&self, entry: AuditEntry);
    /// Puts a request before the user, in the chat and the Inbox, for [`crate::WAIT_LIFETIME`].
    /// Answers its id. One action of a session waits at a time.
    fn ask(&self, ask: Ask<'_>) -> Result<String, Error>;
    /// The user started it. Succeeds once, for a request that waits, with the vault unlocked.
    fn claim(&self, request_id: &str) -> Result<(), Error>;
    /// Takes back the action of the session that waits: what it was asked from no longer holds.
    fn retract(&self, session_id: &str);
    /// How the request ended without a start; `None` while it waits or once it was started.
    fn ending(&self, request_id: &str) -> Option<End>;
    /// Whether the session is in Plan mode, where nothing may change.
    fn planning<'a>(&'a self, session_id: &'a str) -> Answer<'a, Result<bool, Error>>;
    /// The text as an agent may read it: each stored secret in it hidden.
    fn mask<'a>(&'a self, text: &'a str) -> Answer<'a, Result<String, Error>>;
    /// Records one step of a request the user is asked to start.
    fn audit_action(&self, entry: ActionAudit);
}

/// A request to put before the user.
pub struct Ask<'a> {
    pub session_id: &'a str,
    pub workspace_id: &'a str,
    /// The action's label.
    pub label: &'static str,
    /// What the module says this one will do, one line; may be empty.
    pub body: String,
    pub effect: Effect,
}

/// One step of a request the user is asked to start. Names and codes only.
#[derive(Debug)]
pub struct ActionAudit {
    pub session_id: String,
    pub workspace_id: String,
    /// Empty for an action that is not registered.
    pub action: &'static str,
    /// `made`, `started` or `ended`.
    pub stage: &'static str,
    pub result: &'static str,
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
#[derive(Clone)]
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
    /// Set when the user is asked to start an action; `request_id` is that request's.
    pub action: Option<AskedAction>,
}

/// The action a window offers to start. Only the user starts it.
#[derive(Clone)]
pub struct AskedAction {
    pub id: &'static str,
    pub label: &'static str,
    pub effect: Effect,
    /// What the agent will learn, to show before the user starts (UIA-29): as asked, and when the
    /// user has changed something.
    pub tells: String,
    pub tells_when_edited: String,
}

impl AskedAction {
    pub(crate) fn of(action: &Action, effect: Effect) -> Self {
        // Each sentence is true as it stands: it is what the user agrees to.
        let mut names = action.counts.join(", ");
        for (name, _) in &action.fields {
            if !names.is_empty() {
                names.push_str(", ");
            }
            names.push_str(name);
        }
        let named = if names.is_empty() { names } else { format!(", these results: {names}") };
        let learns = format!(
            "The agent learns whether it worked{named}, how far it got and any error message. Of a field only you fill it is told \
             the name, never the value."
        );
        let tells = format!("{learns} Nothing else is sent to it.");
        let tells_when_edited = format!(
            "{learns} It also gets the names and new values of what you changed. A stored secret is hidden; other text you typed is \
             sent as it is."
        );
        Self { id: action.id, label: action.label, effect, tells, tells_when_edited }
    }
}

/// One filled field with what the app needs to show it, so the app keeps no copy of the registry.
#[derive(Clone)]
pub struct Filled {
    pub field: Field,
    pub value: Value,
}

/// What was asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verb {
    Open,
    Prefill,
    /// Asking the user to start an action: only arguments that did not parse are counted as one.
    Request,
}

impl Verb {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Prefill => "prefill",
            Self::Request => "request",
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
